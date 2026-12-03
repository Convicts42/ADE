//! Les agents meurent avec Atlas Editor.
//!
//! Sous Windows, un processus enfant survit à son parent. Chaque agent est donc
//! rattaché à un « Job Object » réglé pour tuer tous ses membres (et leurs
//! propres enfants) quand la dernière poignée se ferme, c'est-à-dire quand
//! Atlas Editor s'arrête, même brutalement. Aucune session ne reste orpheline à
//! consommer de la mémoire.
//!
//! Sous macOS et Linux, chaque agent démarre dans son propre groupe de
//! processus ([`prepare`]) : l'arrêter arrête aussi ce qu'il a lancé (cargo,
//! les tests, un serveur), et Atlas Editor arrête tous les groupes encore vivants en
//! quittant ([`stop_all`]).

#[cfg(windows)]
mod imp {
    use std::os::windows::io::RawHandle;
    use std::sync::OnceLock;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// La poignée du job, gardée ouverte pour toute la vie du processus.
    static JOB: OnceLock<usize> = OnceLock::new();

    fn job() -> Option<usize> {
        let handle = *JOB.get_or_init(|| {
            // SAFETY : appels Win32 documentés ; la structure est initialisée à zéro
            // puis seul le drapeau de limite est renseigné.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return 0;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 { 0 } else { job as usize }
            }
        });
        (handle != 0).then_some(handle)
    }

    pub fn adopt(process: RawHandle) {
        if let Some(job) = job() {
            // SAFETY : `process` est la poignée d'un enfant vivant, fournie par tokio.
            unsafe {
                AssignProcessToJobObject(job as _, process as _);
            }
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    /// Les groupes des agents vivants (leur numéro est celui de leur chef).
    static GROUPS: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

    fn groups() -> std::sync::MutexGuard<'static, BTreeSet<i32>> {
        GROUPS.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn adopt(pid: u32) {
        groups().insert(pid as i32);
    }

    pub fn forget(pid: u32) {
        groups().remove(&(pid as i32));
    }

    pub fn kill(pid: u32, signal: i32) {
        // SAFETY : `killpg` n'agit que sur le groupe nommé ; un groupe disparu rend ESRCH.
        unsafe {
            libc::killpg(pid as i32, signal);
        }
    }

    pub fn stop_all() {
        let all: Vec<i32> = std::mem::take(&mut *groups()).into_iter().collect();
        for group in all {
            kill(group as u32, libc::SIGTERM);
        }
    }
}

/// Avant le lancement d'un agent ou d'une vérification : sous macOS et Linux,
/// son propre groupe de processus, pour l'arrêter avec tout ce qu'il lance.
pub fn prepare(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Rattache au job d'Atlas Editor un processus lancé hors de tokio (un shell
/// intégré), par sa poignée Windows.
#[cfg(windows)]
pub fn adopt_handle(process: std::os::windows::io::RawHandle) {
    imp::adopt(process);
}

/// Rattache le processus `child` au job d'Atlas Editor (Windows), ou retient son
/// groupe pour l'arrêter en quittant (macOS, Linux).
pub fn adopt(child: &tokio::process::Child) {
    #[cfg(windows)]
    if let Some(handle) = child.raw_handle() {
        imp::adopt(handle);
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        imp::adopt(pid);
    }
    #[cfg(not(any(windows, unix)))]
    let _ = child;
}

/// Arrête `child` et tout ce qu'il a lancé.
pub async fn kill(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        imp::kill(pid, libc::SIGKILL);
        imp::forget(pid);
    }
    let _ = child.kill().await;
}

/// Le processus `pid` (lu avant sa fin) est terminé : son groupe n'est plus à arrêter.
pub fn forget(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        imp::forget(pid);
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// Attend que le processus `pid` soit terminé, au plus `timeout` ; vrai s'il
/// l'est. Sert au redémarrage après une mise à jour : le nouvel Atlas Editor attend
/// que l'ancien ait rendu ses projets.
pub fn wait_for_exit(pid: u32, timeout: std::time::Duration) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
        // SAFETY : poignée ouverte puis refermée ici ; une poignée nulle veut dire
        // que le processus n'existe plus (ou plus pour nous).
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return true;
            }
            let waited = WaitForSingleObject(handle, timeout.as_millis().min(u32::MAX as u128) as u32);
            CloseHandle(handle);
            waited == WAIT_OBJECT_0
        }
    }
    #[cfg(unix)]
    {
        let started = std::time::Instant::now();
        // SAFETY : le signal 0 ne fait que demander si le processus existe.
        while unsafe { libc::kill(pid as i32, 0) } == 0 {
            if started.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (pid, timeout);
        true
    }
}

/// Atlas Editor quitte : sous macOS et Linux, les agents encore en vie s'arrêtent
/// avec lui (sous Windows, le job s'en charge).
pub fn stop_all() {
    #[cfg(unix)]
    imp::stop_all();
}
