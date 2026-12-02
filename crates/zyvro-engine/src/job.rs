//! Les agents meurent avec Zyvro.
//!
//! Sous Windows, un processus enfant survit à son parent. Chaque agent est donc
//! rattaché à un « Job Object » réglé pour tuer tous ses membres (et leurs
//! propres enfants) quand la dernière poignée se ferme, c'est-à-dire quand
//! Zyvro s'arrête, même brutalement. Aucune session ne reste orpheline à
//! consommer de la mémoire.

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

/// Rattache au job de Zyvro un processus lancé hors de tokio (un shell
/// intégré), par sa poignée Windows.
#[cfg(windows)]
pub fn adopt_handle(process: std::os::windows::io::RawHandle) {
    imp::adopt(process);
}

/// Rattache le processus `child` au job de Zyvro.
pub fn adopt(child: &tokio::process::Child) {
    #[cfg(windows)]
    if let Some(handle) = child.raw_handle() {
        imp::adopt(handle);
    }
    #[cfg(not(windows))]
    let _ = child;
}
