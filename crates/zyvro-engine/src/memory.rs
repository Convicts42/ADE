//! La mémoire de la machine, pour ne lancer une session de plus que si elle a
//! de quoi travailler. Mesuré sur kage : une session Claude Code pèse 230 à
//! 300 Mo, et les compilations qu'elle lance (rustc, éditeur de liens) jusqu'à
//! 2 Go ; c'est ce pic qui fait souffrir la machine, pas Atlas Editor (15 Mo).

/// Ce qu'une session de plus demande de mémoire libre pour démarrer : elle et
/// ses compilations, plus de quoi laisser la machine respirer.
pub const SESSION_NEEDS_MB: u64 = 2_560;

/// La mémoire physique disponible, en Mo ; `None` si le système ne le dit pas.
pub fn available_mb() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..unsafe { std::mem::zeroed() } };
        // SAFETY : la structure est initialisée et sa taille renseignée, comme l'exige l'API.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        (ok != 0).then_some(status.ullAvailPhys / (1024 * 1024))
    }
    #[cfg(target_os = "macos")]
    {
        // Ce que macOS peut rendre tout de suite : pages libres, inactives,
        // spéculatives et purgeables (ce que le Moniteur d'activité tient pour disponible).
        // SAFETY : appels Mach documentés ; la structure est écrite par le noyau,
        // `count` en donne la taille en mots comme l'exige l'API.
        unsafe {
            let mut stats: libc::vm_statistics64 = std::mem::zeroed();
            let mut count = libc::HOST_VM_INFO64_COUNT;
            #[allow(deprecated)]
            let host = libc::mach_host_self();
            let ok = libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut stats).cast(), &mut count);
            let page = libc::sysconf(libc::_SC_PAGESIZE);
            if ok != 0 || page <= 0 {
                return None;
            }
            let pages = stats.free_count as u64 + stats.inactive_count as u64 + stats.speculative_count as u64 + stats.purgeable_count as u64;
            Some(pages * page as u64 / (1024 * 1024))
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb / 1024)
    }
}

/// Combien de sessions de plus la mémoire libre permet (aucune limite si on
/// ne sait pas la lire).
pub fn sessions_room(available_mb: Option<u64>) -> usize {
    available_mb.map_or(usize::MAX, |mb| (mb / SESSION_NEEDS_MB) as usize)
}

/// « 1,4 Go » : la mémoire comme on la lit.
pub fn format_mb(mb: u64) -> String {
    if mb >= 1024 { format!("{:.1} Go", mb as f64 / 1024.0).replace('.', ",") } else { format!("{mb} Mo") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_machine_says_how_much_memory_is_free() {
        let mb = available_mb().expect("lisible sur Windows et Linux");
        assert!(mb > 0);
        assert_eq!(sessions_room(Some(2_000)), 0, "pas de quoi compiler");
        assert_eq!(sessions_room(Some(6_000)), 2);
        assert_eq!(sessions_room(None), usize::MAX);
        assert_eq!(format_mb(1_434), "1,4 Go");
        assert_eq!(format_mb(800), "800 Mo");
    }
}
