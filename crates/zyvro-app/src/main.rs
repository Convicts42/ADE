//! Atlas Editor : la passerelle humaine.
//!
//! Interface native en GPUI (le moteur de rendu GPU de Zed, celui de la
//! réécriture de Discord) : un seul processus, pas de WebView. Le moteur du
//! projet (journal, état, serveur MCP local) tourne dans le même processus.
//!
//! `zyvro [dossier du projet]` : rouvre les projets de la dernière fois, plus
//! celui-ci, à l'écran ; la toute première fois sans argument, le dossier courant.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod assets;
mod checks_form;
mod decisions;
mod icons;
mod instance;
mod knowledge_view;
mod markdown;
mod now;
mod overlays;
mod palette;
mod platform;
mod progress;
mod projects;
mod review;
mod roadmap_view;
mod shortcuts;
mod screens;
mod sidebar;
mod terminal;
mod status_bar;
mod theme;
mod thread;
mod title_bar;
mod tray;
mod ui;
mod updater;
mod workspace;

use gpui_kit::base::{Theme, ThemeAppearance};
use gpui_kit::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::{App, Bounds, Hsla, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, px, size};

use crate::tray::TrayEvent;
use crate::workspace::Workspace;

/// La première fermeture de la fenêtre explique qu'Atlas Editor continue.
static TOLD_BACKGROUND: AtomicBool = AtomicBool::new(false);

fn main() {
    // Lancé depuis le Finder ou le Dock (macOS) : le PATH de ton terminal,
    // sans lequel ni claude, ni codex, ni git ne seraient trouvés.
    platform::adopt_login_environment();
    // Les projets de la dernière fois, plus celui de la ligne de commande
    // (macOS ajoutait autrefois « -psn_… » aux apps lancées du Finder).
    let mut argument = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--wait-pid" {
            // Relancé par une mise à jour : l'ancienne version rend d'abord ses projets.
            if let Some(pid) = args.next().and_then(|p| p.parse().ok()) {
                zyvro_engine::job::wait_for_exit(pid, Duration::from_secs(30));
            }
        } else if !arg.starts_with("-psn") && !arg.starts_with("--") && argument.is_none() {
            argument = Some(std::path::PathBuf::from(arg));
        }
    }
    updater::clean_up();
    platform::adopt_old_settings();
    // Atlas Editor tourne déjà : il ouvre ce dossier dans un onglet, celle-ci s'arrête.
    if instance::hand_over(argument.clone()) {
        return;
    }
    let (mut roots, shown) = projects::at_launch(argument, projects::remembered());
    // Premier lancement depuis le Finder : le dossier courant est « / », Atlas Editor
    // demande quel projet ouvrir.
    if roots == [std::path::PathBuf::from(".")] && platform::launched_without_folder() {
        match platform::choose_project_folder() {
            Some(folder) => roots = vec![folder],
            None => return,
        }
    }
    let mut slots: Vec<projects::Slot> = Vec::new();
    let mut active = 0;
    let mut refused: Vec<String> = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        match projects::open(root) {
            Ok(opened) => {
                if i == shown {
                    active = slots.len();
                }
                let name = opened.engine.name();
                slots.push(projects::Slot { root: opened.engine.root().to_path_buf(), name, held: Some(opened) });
            }
            Err(e) => refused.push(format!("« {} » : {e}", root.display())),
        }
    }
    if slots.is_empty() {
        platform::fatal("Atlas Editor ne peut ouvrir aucun projet", &refused.join("\n"));
        std::process::exit(1);
    }
    for r in &refused {
        eprintln!("projet laissé fermé : {r}");
    }
    projects::remember(&slots, active);
    instance::listen();
    updater::start();
    let name = if slots.len() > 1 { format!("{} projets", slots.len()) } else { slots[0].name.clone() };

    let application = gpui_kit::application().with_assets(assets::Assets);
    // macOS : un dossier déposé sur l'icône du Dock (ou `open -a "Atlas Editor" dossier`)
    // s'ouvre dans un onglet ; un clic sur l'icône ramène la fenêtre cachée.
    application.on_open_urls(|urls| {
        for url in urls {
            if let Some(path) = url.strip_prefix("file://") {
                instance::open_here(std::path::PathBuf::from(platform::decode_url_path(path)));
            }
        }
    });
    application.on_reopen(|cx| cx.activate(true));
    application.run(move |cx: &mut App| {
        gpui_kit::init(cx);
        if let Err(e) = cx.text_system().add_fonts(theme::embedded_fonts()) {
            eprintln!("polices embarquées refusées : {e}");
        }
        let installed = cx.text_system().all_font_names();
        if cfg!(debug_assertions) {
            println!("polices   {}", installed.iter().filter(|f| f.starts_with("Geist")).cloned().collect::<Vec<_>>().join(", "));
        }
        theme::pick_fonts(&installed);
        apply_base_theme(cx);
        actions::bind_keys(cx);
        // macOS : le menu de l'app (⌘Q), et les agents arrêtés quand Atlas Editor quitte
        // (sous Windows, le job s'en charge).
        if cfg!(target_os = "macos") {
            cx.set_menus(vec![gpui_kit::Menu {
                name: "Atlas Editor".into(),
                items: vec![gpui_kit::MenuItem::action("Cacher Atlas Editor", actions::HideApp), gpui_kit::MenuItem::separator(), gpui_kit::MenuItem::action("Quitter Atlas Editor", actions::QuitApp)],
                disabled: false,
            }]);
        }
        cx.on_app_quit(|_| async { zyvro_engine::job::stop_all() }).detach();
        // L'icône de la zone de notification : sans elle, fermer la fenêtre quitte Atlas Editor.
        let in_tray = tray::install(&format!("Atlas Editor · {name}"));
        if cfg!(debug_assertions) {
            println!("icône    {}", tray::handle().map_or_else(|| "refusée".to_owned(), |h| format!("{h:#x}")));
        }

        let options = WindowOptions {
            window_bounds: Some(window_bounds(cx)),
            titlebar: Some(TitlebarOptions {
                title: Some("Atlas Editor".into()),
                appears_transparent: true,
                // macOS : les trois boutons de la fenêtre, centrés dans la barre de titre d'Atlas Editor.
                traffic_light_position: cfg!(target_os = "macos").then(|| gpui_kit::point(px(15.), px(15.))),
            }),
            window_min_size: Some(size(px(960.), px(600.))),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("atlas-editor".into()),
            ..Default::default()
        };

        let (window_handle, workspace) = gpui_kit::open_window(options, cx, |window, cx| {
            if let Ok(raw) = raw_window_handle::HasWindowHandle::window_handle(window)
                && let raw_window_handle::RawWindowHandle::Win32(w) = raw.as_raw()
            {
                tray::set_main_window(w.hwnd.get());
            }
            // Fermer la fenêtre la cache : les agents continuent, l'icône la rouvre.
            if in_tray {
                window.on_window_should_close(cx, |_, _| {
                    tray::hide_main();
                    if !TOLD_BACKGROUND.swap(true, Ordering::Relaxed) {
                        tray::notify(
                            "Atlas Editor continue en arrière-plan",
                            "Les agents travaillent ; je te préviens quand une décision t’attend. Un clic sur l’icône rouvre Atlas Editor, le clic droit permet de quitter.",
                        );
                    }
                    false
                });
            } else if cfg!(target_os = "macos") {
                // macOS : fermer la fenêtre cache Atlas Editor, comme ⌘H ; les agents
                // continuent, un clic sur l'icône du Dock la ramène. ⌘Q quitte.
                window.on_window_should_close(cx, |_, cx| {
                    cx.hide();
                    if !TOLD_BACKGROUND.swap(true, Ordering::Relaxed) {
                        platform::notify("Atlas Editor continue en arrière-plan", "Les agents travaillent. Un clic sur l’icône du Dock rouvre Atlas Editor, ⌘Q le quitte.");
                    }
                    false
                });
            }
            let workspace = cx.new(|cx| {
                let mut ws = Workspace::new(slots, active, cx);
                if !refused.is_empty() {
                    let title = if refused.len() > 1 { "Des projets sont restés fermés" } else { "Un projet est resté fermé" };
                    ws.notify_error(title, &refused.join(" ; "), cx);
                }
                ws
            });
            // La place de la fenêtre est retenue pour le prochain lancement.
            workspace.update(cx, |ws, cx| ws.watch_window(window, cx));
            workspace.update(cx, |ws, _| ws.apply_zoom(window));
            let focus = workspace.read(cx).focus.clone();
            window.focus(&focus, cx);
            workspace
        })
        .expect("ouverture de la fenêtre Atlas Editor");
        cx.activate(true);

        // Les clics sur l'icône et les ouvertures confiées par une autre
        // instance, relevés quatre fois par seconde.
        {
            cx.spawn(async move |cx| {
                let mut ticks: u32 = 0;
                loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    // Chaque seconde : es-tu devant ce projet ? (le résumé de ton absence en dépend)
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(4) {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            workspace.update(cx, |ws, cx| ws.note_presence(window, cx));
                        });
                    }
                    // Une vérification demandée à la main : son verdict.
                    if let Some(verdict) = updater::take_verdict() {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            workspace.update(cx, |ws, cx| ws.announce_check(&verdict, cx));
                        });
                    }
                    // Une mise à jour vient d'être téléchargée : on l'annonce une fois.
                    if let Some(version) = updater::take_news() {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            workspace.update(cx, |ws, cx| ws.announce_update(&version, cx));
                        });
                    }
                    for request in instance::take() {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            workspace.update(cx, |ws, cx| {
                                ws.reopen(false, window, cx);
                                window.activate_window();
                                if let Some(root) = request.open {
                                    ws.add_project(root, window, cx);
                                }
                            })
                        });
                    }
                    while let Some(event) = tray::try_event() {
                        let quit = event == TrayEvent::Quit;
                        let _ = window_handle.update(cx, |_, window, cx| {
                            workspace.update(cx, |ws, cx| match event {
                                TrayEvent::Quit => ws.quit(true, cx),
                                TrayEvent::Open => ws.reopen(false, window, cx),
                                TrayEvent::NotificationClicked => ws.reopen(true, window, cx),
                                TrayEvent::NextDecision => {
                                    ws.reopen(false, window, cx);
                                    ws.run(zyvro_core::Action::NextDecision, window, cx);
                                }
                                TrayEvent::ToggleDoNotDisturb => ws.run(zyvro_core::Action::ToggleDoNotDisturb, window, cx),
                                TrayEvent::ToggleAgents => ws.run(zyvro_core::Action::ToggleAgents, window, cx),
                            })
                        });
                        if quit {
                            return;
                        }
                    }
                }
            })
            .detach();
        }
    });
}

/// La fenêtre reprend la place de la dernière fois, si elle tient encore sur
/// un écran branché ; sinon 1440 × 900 au centre.
fn window_bounds(cx: &App) -> WindowBounds {
    let saved = projects::remembered().window.filter(projects::WindowState::plausible);
    let fits = |b: &Bounds<gpui_kit::Pixels>| {
        // Au moins un coin de 120 px visible sur un écran : on peut la rattraper.
        cx.displays().iter().any(|d| {
            let screen = d.bounds();
            b.origin.x + px(120.) < screen.origin.x + screen.size.width
                && b.origin.x + b.size.width > screen.origin.x + px(120.)
                && b.origin.y >= screen.origin.y - px(8.)
                && b.origin.y + px(40.) < screen.origin.y + screen.size.height
        })
    };
    match saved {
        Some(w) => {
            let bounds = Bounds::new(gpui_kit::point(px(w.x), px(w.y)), size(px(w.w), px(w.h)));
            match (fits(&bounds), w.maximized) {
                (true, true) => WindowBounds::Maximized(bounds),
                (true, false) => WindowBounds::Windowed(bounds),
                (false, max) => {
                    let centered = Bounds::centered(None, size(px(w.w.min(1440.)), px(w.h.min(900.))), cx);
                    if max { WindowBounds::Maximized(centered) } else { WindowBounds::Windowed(centered) }
                }
            }
        }
        None => WindowBounds::Windowed(Bounds::centered(None, size(px(1440.), px(900.)), cx)),
    }
}

/// Les comportements de gpui-base (champs de saisie…) lisent quelques tokens :
/// on leur donne ceux d'Atlas Editor.
fn apply_base_theme(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    theme.appearance = ThemeAppearance::Dark;
    let colors = &mut theme.tokens.colors;
    *colors = gpui_kit::base::theme_tokens::ColorTokens::dark();
    colors.background = Hsla::from(theme::bg_app());
    colors.foreground = Hsla::from(theme::text_primary());
    colors.muted_foreground = Hsla::from(theme::text_tertiary());
    colors.border = Hsla::from(theme::border_subtle());
    colors.input = Hsla::from(theme::border_default());
    colors.ring = Hsla::from(theme::focus_ring());
    colors.primary = Hsla::from(theme::focus_ring());
    colors.selection = Hsla::from(theme::bg_selected());
}
