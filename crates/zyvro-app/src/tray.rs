//! L'icône d'Atlas Editor dans la zone de notification de Windows.
//!
//! Fermer la fenêtre ne quitte pas Atlas Editor : elle se cache, les agents
//! continuent, et l'icône reste là — un clic rouvre la fenêtre, le menu
//! permet de quitter. Les notifications passent par cette icône (une bulle,
//! que Windows montre comme une notification) : aucune inscription
//! d'application n'est nécessaire, et rien de plus ne tourne.
//!
//! Tout se fait sur le thread de l'interface : la boucle de messages de GPUI
//! distribue aussi ceux de la petite fenêtre cachée qui reçoit les clics sur
//! l'icône. Les clics deviennent des [`TrayEvent`], relevés par l'app.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum TrayEvent {
    /// Un clic sur l'icône, ou « Ouvrir Atlas Editor » dans son menu.
    Open,
    /// Un clic sur la dernière notification.
    NotificationClicked,
    /// « Ton tour » : la prochaine décision qui t'attend.
    NextDecision,
    ToggleDoNotDisturb,
    /// Suspendre ou reprendre les agents du projet à l'écran.
    ToggleAgents,
    Quit,
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
mod fallback {
    use super::TrayEvent;
    pub fn install(_tooltip: &str) -> bool {
        false
    }
    pub fn set_main_window(_hwnd: isize) {}
    pub fn try_event() -> Option<TrayEvent> {
        None
    }
    /// Sans icône de zone de notification : le Centre de notifications (macOS).
    pub fn notify(title: &str, text: &str) {
        crate::platform::notify(title, text);
    }
    pub fn set_status(_tooltip: &str, _waiting: bool) {}
    pub fn set_menu_state(_waiting: u32, _dnd: bool, _paused: bool) {}
    pub fn flash() {}
    pub fn hide_main() {}
    pub fn show_main() {}
    pub fn hidden() -> bool {
        false
    }
    pub fn remove() {}
    pub fn handle() -> Option<isize> {
        None
    }
}
#[cfg(not(windows))]
pub use fallback::*;

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
        HWND_MESSAGE, ICONINFO, IsIconic, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW, SW_HIDE, SW_RESTORE,
        SW_SHOW, SetForegroundWindow, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CONTEXTMENU,
        WM_LBUTTONUP, WM_NULL, WNDCLASSW,
    };

    use super::TrayEvent;

    /// Le message que l'icône envoie à la fenêtre cachée.
    const WM_TRAY: u32 = WM_APP + 1;
    /// Clic gauche et clavier (NOTIFYICON_VERSION_4).
    const NIN_SELECT: u32 = 0x400;
    const NIN_KEYSELECT: u32 = 0x401;
    const NIN_BALLOONUSERCLICK: u32 = 0x405;
    const MENU_OPEN: usize = 1;
    const MENU_QUIT: usize = 2;
    const MENU_NEXT: usize = 3;
    const MENU_DND: usize = 4;
    const MENU_AGENTS: usize = 5;
    const ICON_ID: u32 = 1;

    struct Tray {
        hwnd: isize,
        icon: isize,
        waiting_icon: isize,
    }

    static TRAY: OnceLock<Tray> = OnceLock::new();
    static EVENTS: OnceLock<(Sender<TrayEvent>, Mutex<Receiver<TrayEvent>>)> = OnceLock::new();
    /// La fenêtre d'Atlas Editor.
    static MAIN: AtomicIsize = AtomicIsize::new(0);
    static HIDDEN: AtomicBool = AtomicBool::new(false);
    static WAITING: AtomicBool = AtomicBool::new(false);
    /// Ce que le menu de l'icône montre : décisions qui t'attendent, ne pas déranger, agents suspendus.
    static MENU_WAITING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    static MENU_DND_ON: AtomicBool = AtomicBool::new(false);
    static MENU_PAUSED: AtomicBool = AtomicBool::new(false);

    /// L'état que le menu de l'icône reflète.
    pub fn set_menu_state(waiting: u32, dnd: bool, paused: bool) {
        MENU_WAITING.store(waiting, Ordering::Relaxed);
        MENU_DND_ON.store(dnd, Ordering::Relaxed);
        MENU_PAUSED.store(paused, Ordering::Relaxed);
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Copie `s` dans un tableau UTF-16 de taille fixe, tronqué et terminé par un zéro.
    fn fill<const N: usize>(dst: &mut [u16; N], s: &str) {
        let units: Vec<u16> = s.encode_utf16().take(N - 1).collect();
        dst[..units.len()].copy_from_slice(&units);
        dst[units.len()] = 0;
    }

    fn send(event: TrayEvent) {
        if let Some((tx, _)) = EVENTS.get() {
            let _ = tx.send(event);
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_TRAY {
            match (lparam & 0xFFFF) as u32 {
                NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => send(TrayEvent::Open),
                NIN_BALLOONUSERCLICK => send(TrayEvent::NotificationClicked),
                WM_CONTEXTMENU => unsafe { menu(hwnd) },
                _ => {}
            }
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe fn menu(hwnd: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            use windows_sys::Win32::UI::WindowsAndMessaging::{MF_CHECKED, MF_GRAYED};
            let waiting = MENU_WAITING.load(Ordering::Relaxed);
            let open = wide("Ouvrir Atlas Editor");
            let next = wide(&if waiting > 0 { format!("Ton tour ({waiting})") } else { "Ton tour : rien ne t’attend".to_owned() });
            let dnd = wide("Ne pas déranger");
            let agents = wide(if MENU_PAUSED.load(Ordering::Relaxed) { "Reprendre les agents" } else { "Suspendre les agents" });
            let quit = wide("Quitter Atlas Editor (les agents s’arrêtent)");
            AppendMenuW(menu, MF_STRING, MENU_OPEN, open.as_ptr());
            AppendMenuW(menu, MF_STRING | if waiting == 0 { MF_GRAYED } else { 0 }, MENU_NEXT, next.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING | if MENU_DND_ON.load(Ordering::Relaxed) { MF_CHECKED } else { 0 }, MENU_DND, dnd.as_ptr());
            AppendMenuW(menu, MF_STRING, MENU_AGENTS, agents.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            // Sans cela, le menu ne se ferme pas quand on clique ailleurs.
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, std::ptr::null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match chosen as usize {
                MENU_OPEN => send(TrayEvent::Open),
                MENU_NEXT => send(TrayEvent::NextDecision),
                MENU_DND => send(TrayEvent::ToggleDoNotDisturb),
                MENU_AGENTS => send(TrayEvent::ToggleAgents),
                MENU_QUIT => send(TrayEvent::Quit),
                _ => {}
            }
        }
    }

    /// L'icône, dessinée ici : un carré bleu arrondi et un Z blanc ; une pastille
    /// ambre quand une décision t'attend.
    fn draw_icon(waiting: bool) -> isize {
        const S: i32 = 32;
        let mut pixels = vec![0u32; (S * S) as usize];
        let blue = 0xFF2F_6BEA_u32;
        let white = 0xFFFF_FFFF_u32;
        let amber = 0xFFF5_A524_u32;
        for y in 0..S {
            for x in 0..S {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                // Carré arrondi, rayon 7, marge 1.
                let (cx, cy) = (fx.clamp(8.0, 24.0), fy.clamp(8.0, 24.0));
                let inside = (fx - cx).powi(2) + (fy - cy).powi(2) <= 49.0;
                if !inside {
                    continue;
                }
                let mut color = blue;
                // Le A : deux jambes de 3,8 de large qui se rejoignent en un sommet
                // plat (le logo, sans l'orbe : trop petit ici pour se lire).
                if (7.0..=25.0).contains(&fy) {
                    let half_out = 2.4 + (fy - 7.0) * 0.4;
                    let half_in = (fy - 11.0) * 0.4;
                    let dx = (fx - 16.0).abs();
                    if dx <= half_out && (fy < 11.0 || dx >= half_in) {
                        color = white;
                    }
                }
                pixels[(y * S + x) as usize] = color;
            }
        }
        if waiting {
            for y in 0..S {
                for x in 0..S {
                    let d = ((x as f32 + 0.5) - 25.0).powi(2) + ((y as f32 + 0.5) - 7.0).powi(2);
                    if d <= 42.0 {
                        pixels[(y * S + x) as usize] = if d <= 25.0 { amber } else { 0xFF0B_0C10 };
                    }
                }
            }
        }
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: S,
                biHeight: -S,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let color = CreateDIBSection(std::ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if color.is_null() || bits.is_null() {
                return 0;
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
            let mask_bits = vec![0u8; (S * S / 8) as usize];
            let mask = CreateBitmap(S, S, 1, 1, mask_bits.as_ptr() as _);
            let icon_info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let icon = CreateIconIndirect(&icon_info);
            DeleteObject(color);
            DeleteObject(mask);
            icon as isize
        }
    }

    fn base(tray: &Tray) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = tray.hwnd as HWND;
        nid.uID = ICON_ID;
        nid
    }

    /// Pose l'icône dans la zone de notification. Faux si Windows la refuse :
    /// fermer la fenêtre quittera alors Atlas Editor, comme avant.
    pub fn install(tooltip: &str) -> bool {
        if TRAY.get().is_some() {
            return true;
        }
        let (tx, rx) = channel();
        let _ = EVENTS.set((tx, Mutex::new(rx)));
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = wide("ZyvroTray");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let title = wide("Atlas Editor");
            let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), instance, std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            let tray = Tray { hwnd: hwnd as isize, icon: draw_icon(false), waiting_icon: draw_icon(true) };
            let mut nid = base(&tray);
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = tray.icon as _;
            fill(&mut nid.szTip, tooltip);
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                return false;
            }
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &nid);
            let _ = TRAY.set(tray);
        }
        true
    }

    /// Retire l'icône (à la fermeture d'Atlas Editor), sans quoi elle resterait
    /// affichée jusqu'au survol de la souris.
    pub fn remove() {
        if let Some(tray) = TRAY.get() {
            let nid = base(tray);
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
    }

    /// La fenêtre cachée qui reçoit les clics sur l'icône (pour les essais).
    pub fn handle() -> Option<isize> {
        TRAY.get().map(|t| t.hwnd)
    }

    pub fn set_main_window(hwnd: isize) {
        MAIN.store(hwnd, Ordering::Relaxed);
    }

    pub fn try_event() -> Option<TrayEvent> {
        EVENTS.get()?.1.lock().ok()?.try_recv().ok()
    }

    /// Une notification Windows, attachée à l'icône.
    pub fn notify(title: &str, text: &str) {
        let Some(tray) = TRAY.get() else { return };
        let mut nid = base(tray);
        nid.uFlags = NIF_INFO;
        fill(&mut nid.szInfoTitle, title);
        fill(&mut nid.szInfo, text);
        nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        nid.hBalloonIcon = tray.icon as _;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// L'infobulle de l'icône, et sa pastille quand une décision t'attend.
    pub fn set_status(tooltip: &str, waiting: bool) {
        let Some(tray) = TRAY.get() else { return };
        let mut nid = base(tray);
        nid.uFlags = NIF_TIP | NIF_SHOWTIP;
        fill(&mut nid.szTip, tooltip);
        if WAITING.swap(waiting, Ordering::Relaxed) != waiting {
            nid.uFlags |= NIF_ICON;
            nid.hIcon = (if waiting { tray.waiting_icon } else { tray.icon }) as _;
        }
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// Le bouton de la barre des tâches clignote jusqu'à ce que tu reviennes à la fenêtre.
    pub fn flash() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx};
        let hwnd = MAIN.load(Ordering::Relaxed);
        if hwnd == 0 || HIDDEN.load(Ordering::Relaxed) {
            return;
        }
        let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: hwnd as HWND, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
        unsafe { FlashWindowEx(&info) };
    }

    pub fn hide_main() {
        let hwnd = MAIN.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
            HIDDEN.store(true, Ordering::Relaxed);
        }
    }

    pub fn show_main() {
        let hwnd = MAIN.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                ShowWindow(hwnd as HWND, SW_SHOW);
                if IsIconic(hwnd as HWND) != 0 {
                    ShowWindow(hwnd as HWND, SW_RESTORE);
                }
                SetForegroundWindow(hwnd as HWND);
            }
            HIDDEN.store(false, Ordering::Relaxed);
        }
    }

    /// La fenêtre est cachée : Atlas Editor tourne en arrière-plan.
    pub fn hidden() -> bool {
        HIDDEN.load(Ordering::Relaxed)
    }
}
