//! Ce qui change d'un système à l'autre, hors de la fenêtre : où Atlas Editor garde
//! ses réglages, l'environnement d'une app lancée depuis le Finder, le choix
//! du premier projet, les notifications et les touches affichées.

use std::path::PathBuf;

/// Le dossier des réglages d'Atlas Editor (liste des projets, instance) :
/// `%APPDATA%\Atlas Editor` sous Windows, `~/Library/Application Support/Atlas Editor` sous
/// macOS, `~/.config/Atlas Editor` ailleurs.
pub(crate) fn app_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".config")))
    }?;
    Some(base.join("Atlas Editor"))
}

/// Premier lancement sous le nom d'Atlas Editor : la liste des projets
/// ouverts et la place de la fenêtre de Zyvro (l'ancien nom) sont reprises.
pub(crate) fn adopt_old_settings() {
    let Some(new) = app_dir() else { return };
    let Some(old) = new.parent().map(|base| base.join("Zyvro")) else { return };
    if !old.is_dir() {
        return;
    }
    let _ = std::fs::create_dir_all(&new);
    for name in ["projects.json", "projects-dev.json"] {
        let (from, to) = (old.join(name), new.join(name));
        if from.is_file() && !to.exists() {
            let _ = std::fs::copy(from, to);
        }
    }
}

/// Lancée depuis le Finder ou le Dock, une app macOS ne reçoit pas le PATH du
/// terminal (seulement `/usr/bin:/bin:/usr/sbin:/sbin`) : ni `claude`, ni
/// `codex`, ni `gh`, ni `cargo` ne seraient trouvés. Atlas Editor lit donc le PATH
/// de ton shell de connexion, et ajoute les dossiers habituels (Homebrew,
/// Cargo, npm) s'ils n'y sont pas. À appeler avant tout autre fil.
pub(crate) fn adopt_login_environment() {
    #[cfg(target_os = "macos")]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
        const MARK: &str = "__ZYVRO_PATH__";
        // -i et -l : les PATH ajoutés dans .zshrc comme dans .zprofile ; les
        // marques isolent la valeur de ce que le shell affiche en démarrant.
        let script = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
        // Au plus 4 s : un .zshrc qui attendrait quelque chose ne bloque pas Atlas Editor.
        let read = (|| {
            use std::io::Read;
            let mut child = std::process::Command::new(&shell)
                .args(["-i", "-l", "-c", &script])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let started = std::time::Instant::now();
            while child.try_wait().ok()?.is_none() {
                if started.elapsed() > std::time::Duration::from_secs(4) {
                    let _ = child.kill();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let mut out = String::new();
            child.stdout.take()?.read_to_string(&mut out).ok()?;
            Some(out)
        })();
        let from_shell = read.and_then(|out| out.split(MARK).nth(1).map(str::to_owned)).filter(|p| !p.is_empty());
        let current = std::env::var("PATH").unwrap_or_default();
        let mut dirs: Vec<String> = Vec::new();
        for dir in from_shell.iter().flat_map(|p| p.split(':')).chain(current.split(':')) {
            if !dir.is_empty() && !dirs.iter().any(|d| d == dir) {
                dirs.push(dir.to_owned());
            }
        }
        let home = std::env::var("HOME").unwrap_or_default();
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", &format!("{home}/.cargo/bin"), &format!("{home}/.local/bin"), &format!("{home}/.npm-global/bin"), &format!("{home}/.bun/bin")] {
            if !dirs.iter().any(|d| d == dir) && std::path::Path::new(dir).is_dir() {
                dirs.push(dir.to_owned());
            }
        }
        // SAFETY : appelé au tout début de `main`, avant qu'aucun autre fil ne lise l'environnement.
        unsafe { std::env::set_var("PATH", dirs.join(":")) };
    }
}

/// Le dossier courant ne peut pas servir de projet : l'app a été lancée
/// depuis le Finder (dossier courant `/`) sans projet retenu.
pub(crate) fn launched_without_folder() -> bool {
    let Ok(cwd) = std::env::current_dir() else { return true };
    if cfg!(target_os = "macos") {
        return cwd.parent().is_none();
    }
    // Windows : lancé du menu Démarrer, le dossier courant est celui de l'app (ou System32).
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from));
    exe_dir.is_some_and(|d| crate::projects::same(&d, &cwd)) || cwd.ends_with("System32") || cwd.ends_with("system32")
}

/// Demande le dossier d'un projet, avant que la fenêtre n'existe (premier
/// lancement depuis le Finder). `None` si l'humain annule.
pub(crate) fn choose_project_folder() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("osascript")
            .args(["-e", "POSIX path of (choose folder with prompt \"Choisis le dossier d’un projet à ouvrir dans Atlas Editor\")"])
            .output()
            .ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (out.status.success() && !path.is_empty()).then(|| PathBuf::from(path))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Le sélecteur de dossiers de Windows, par PowerShell : rien à embarquer pour un premier lancement.
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = 'Choisis le dossier d’un projet à ouvrir dans Atlas Editor'; $d.UseDescriptionForTitle = $true; if ($d.ShowDialog() -eq 'OK') { [Console]::OutputEncoding = [Text.Encoding]::UTF8; $d.SelectedPath }";
        let out = std::process::Command::new("powershell").args(["-NoProfile", "-STA", "-Command", script]).creation_flags(0x0800_0000).output().ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (out.status.success() && !path.is_empty()).then(|| PathBuf::from(path))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    None
}

/// Une erreur qui empêche Atlas Editor de démarrer : une boîte de message
/// (l'app n'a pas de console sous Windows), sinon la sortie d'erreur.
pub(crate) fn fatal(title: &str, text: &str) {
    eprintln!("{title} : {text}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (t, b) = (wide(title), wide(text));
        unsafe { MessageBoxW(std::ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR) };
    }
}

/// Le chemin d'une URL `file://` (« /Users/moi/Mes%20projets/x/ »), décodé.
pub(crate) fn decode_url_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    if text.len() > 1 { text.trim_end_matches('/').to_owned() } else { text }
}

/// Depuis combien de temps (ms) personne n'a touché ni au clavier ni à la
/// souris, sur toute la session ; `None` si le système ne le dit pas.
pub(crate) fn idle_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY : une structure locale, initialisée avec sa taille.
        if unsafe { GetLastInputInfo(&mut info) } == 0 {
            return None;
        }
        // SAFETY : sans argument.
        let now = unsafe { GetTickCount() };
        Some(u64::from(now.wrapping_sub(info.dwTime)))
    }
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(source: i32, event_type: u32) -> f64;
        }
        // kCGEventSourceStateCombinedSessionState, kCGAnyInputEventType.
        // SAFETY : une fonction pure de CoreGraphics, sans pointeur.
        let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
        (secs.is_finite() && secs >= 0.0).then(|| (secs * 1000.0) as u64)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

/// Une notification du système, quand Atlas Editor n'a pas d'icône de zone de
/// notification pour la porter (macOS) : par le Centre de notifications.
pub(crate) fn notify(title: &str, text: &str) {
    #[cfg(target_os = "macos")]
    {
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"Atlas Editor\" subtitle \"{}\"", quote(text), quote(title));
        let _ = std::process::Command::new("osascript").args(["-e", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (title, text);
}

/// Une touche telle qu'on l'écrit sur ce système. Dans l'app, « Ctrl » est la
/// touche des raccourcis (⌘ sur Mac) ; « Contrôle » la touche Contrôle
/// elle-même (les shells, Ctrl+Tab) ; « Maj », « Alt » et « Entrée » sont les
/// noms de Windows.
pub(crate) fn key_label(key: &str) -> &str {
    if cfg!(target_os = "macos") {
        match key {
            "Ctrl" => "⌘",
            "Contrôle" => "⌃",
            "Maj" => "⇧",
            "Alt" => "⌥",
            "Entrée" => "↩",
            "Échap" => "⎋",
            other => other,
        }
    } else {
        match key {
            "Contrôle" => "Ctrl",
            other => other,
        }
    }
}

/// Un texte qui cite des touches (« Ctrl + et Ctrl − ») : les mêmes noms, ceux du système.
pub(crate) fn keys_in_text(text: &str) -> String {
    if cfg!(target_os = "macos") { text.replace("Contrôle ", "⌃").replace("Ctrl ", "⌘").replace("Ctrl+", "⌘").replace("Maj ", "⇧") } else { text.replace("Contrôle", "Ctrl") }
}

/// « Montrer dans l'Explorateur » ou « dans le Finder », selon le système.
pub(crate) fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") { "Montrer dans le Finder" } else { "Montrer dans l’Explorateur" }
}

/// Le dossier d'un projet, ouvert dans le gestionnaire de fichiers du système.
pub(crate) fn open_folder_label() -> &'static str {
    if cfg!(target_os = "macos") { "Ouvrir le dossier dans le Finder" } else { "Ouvrir le dossier dans l’Explorateur" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_like_the_system_writes_them() {
        if cfg!(target_os = "macos") {
            assert_eq!(key_label("Ctrl"), "⌘");
            assert_eq!(key_label("Contrôle"), "⌃");
            assert_eq!(keys_in_text("Ctrl + et Ctrl −"), "⌘+ et ⌘−");
        } else {
            assert_eq!(key_label("Ctrl"), "Ctrl");
            assert_eq!(key_label("Contrôle"), "Ctrl");
            assert_eq!(keys_in_text("Contrôle Tab"), "Ctrl Tab");
        }
        assert!(app_dir().is_some_and(|d| d.ends_with("Atlas Editor")));
        assert_eq!(decode_url_path("/Users/moi/Mes%20projets/AGE/"), "/Users/moi/Mes projets/AGE");
        assert_eq!(decode_url_path("/Users/moi/caf%C3%A9"), "/Users/moi/café");
        assert_eq!(decode_url_path("/x%2"), "/x%2");
        assert_eq!(decode_url_path("/x%é"), "/x%é", "pas de coupure au milieu d’'un caractère");
    }
}
