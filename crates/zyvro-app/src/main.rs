//! Zyvro : la passerelle humaine.
//!
//! Interface native en GPUI (le moteur de rendu GPU de Zed, celui de la
//! réécriture de Discord) : un seul processus, pas de WebView. Le moteur du
//! projet (journal, état, serveur MCP local) tourne dans le même processus.
//!
//! `zyvro [dossier du projet]` : sans argument, le dossier courant.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod assets;
mod checks_form;
mod decisions;
mod icons;
mod knowledge_view;
mod overlays;
mod palette;
mod review;
mod screens;
mod sidebar;
mod status_bar;
mod theme;
mod thread;
mod title_bar;
mod tray;
mod ui;
mod workspace;

use gpui_kit::base::{Theme, ThemeAppearance};
use gpui_kit::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::{App, Bounds, Hsla, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, px, size};
use zyvro_engine::{AgentsConfig, Engine, McpServer, Orchestrator};

use crate::tray::TrayEvent;
use crate::workspace::Workspace;

/// La première fermeture de la fenêtre explique que Zyvro continue.
static TOLD_BACKGROUND: AtomicBool = AtomicBool::new(false);

fn main() {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let engine = match Engine::open(&root) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("Zyvro ne peut pas ouvrir le projet « {root} » : {e}");
            std::process::exit(1);
        }
    };
    let mcp = match McpServer::start(engine.clone()) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("Zyvro ne peut pas démarrer son serveur MCP : {e}");
            std::process::exit(1);
        }
    };
    let agents = Orchestrator::start(engine.clone(), &mcp, AgentsConfig::default());
    // En développement seulement : de quoi brancher un agent à la main.
    if cfg!(debug_assertions) {
        println!("projet   {}", engine.root().display());
        println!("url      {}", mcp.url());
        println!("manager  {}", mcp.grant(zyvro_core::Actor::Manager));
        println!("agent    {}", mcp.grant(zyvro_core::Actor::Agent("essai".into())));
        // Pour piloter l'interface par ses outils pendant le développement.
        println!("humain   {}", mcp.grant(zyvro_core::Actor::Human));
    }

    let name = engine.name();
    gpui_kit::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        apply_base_theme(cx);
        actions::bind_keys(cx);
        // L'icône de la zone de notification : sans elle, fermer la fenêtre quitte Zyvro.
        let in_tray = tray::install(&format!("Zyvro · {name}"));
        if cfg!(debug_assertions) {
            println!("icône    {}", tray::handle().map_or_else(|| "refusée".to_owned(), |h| format!("{h:#x}")));
        }

        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Zyvro".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(size(px(960.), px(600.))),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("zyvro".into()),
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
                            "Zyvro continue en arrière-plan",
                            "Les agents travaillent ; je te préviens quand une décision t’attend. Un clic sur l’icône rouvre Zyvro, le clic droit permet de quitter.",
                        );
                    }
                    false
                });
            }
            let workspace = cx.new(|cx| Workspace::new(engine, mcp, agents, cx));
            let focus = workspace.read(cx).focus.clone();
            window.focus(&focus, cx);
            workspace
        })
        .expect("ouverture de la fenêtre Zyvro");
        cx.activate(true);

        // Les clics sur l'icône, relevés quatre fois par seconde.
        if in_tray {
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    while let Some(event) = tray::try_event() {
                        let quit = event == TrayEvent::Quit;
                        let _ = window_handle.update(cx, |_, window, cx| {
                            workspace.update(cx, |ws, cx| match event {
                                TrayEvent::Quit => ws.run(zyvro_core::Action::Quit, window, cx),
                                TrayEvent::Open => ws.reopen(false, window, cx),
                                TrayEvent::NotificationClicked => ws.reopen(true, window, cx),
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

/// Les comportements de gpui-base (champs de saisie…) lisent quelques tokens :
/// on leur donne ceux de Zyvro.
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
