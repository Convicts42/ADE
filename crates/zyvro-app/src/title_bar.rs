//! ZTitleBar (ZDS, `.ui-tbm`) : sans cadre ni menus d'OS. Le logo ouvre le
//! menu de l'app, les projets tiennent dans une piste, la recherche est au
//! centre, puis la cloche, le profil et les contrôles de fenêtre.
//!
//! Le fond est une zone de déplacement native (double-clic pour agrandir,
//! accrochage Windows) ; les boutons de fenêtre sont des zones natives aussi,
//! donc le menu d'accrochage de Windows 11 s'ouvre au survol d'« Agrandir ».
//! Tout élément cliquable de la barre doit masquer la zone de déplacement
//! (`occlude`), sinon Windows le prendrait pour la barre elle-même.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, MouseButton, SharedString, Window, WindowControlArea, div, relative, svg};
use zyvro_core::model::Activity;
use zyvro_core::{Action, IconName};

use crate::assets::{WindowGlyph, window_glyph_path};
use crate::theme::{self, Tone, radius, size, sp, text, u};
use crate::ui;
use crate::workspace::{MenuTarget, Workspace};

/// Hauteur de la barre de titre : les calques qui en partent s'ouvrent dessous.
pub(crate) const TITLE_BAR_H: f32 = 44.0;

/// Largeur maximale d'un onglet de projet : au-delà, le nom se coupe.
const TAB_MAX_W: f32 = 200.0;
/// Hauteur d'un onglet de la piste (ZDS : 26 px ; la piste en fait 32).
const TAB_H: f32 = 26.0;
/// Le champ de recherche, au centre (ZDS : 240 à 480 px, 32 de haut).
const SEARCH_W: f32 = 480.0;
const SEARCH_H: f32 = 32.0;
/// Le badge d'un onglet (ZDS : 16 px).
const TAB_BADGE: f32 = 16.0;
/// Un bouton de fenêtre : discret, 28 px (ZDS `.ui-tbm-win`).
const WIN_BUTTON_W: f32 = 28.0;

/// Les touches des neuf premiers onglets (Ctrl 9 : le dernier).
const TAB_KEYS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

impl Workspace {
    pub(crate) fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let maximized = window.is_maximized();
        let waiting_all = self.waiting_everywhere();
        let menu_tab = match self.context_menu.as_ref().map(|m| m.target) {
            Some(MenuTarget::Project(i)) => Some(i),
            _ => None,
        };

        let closable = self.snapshot.projects.len() > 1;
        let mut projects: Vec<AnyElement> = self
            .snapshot
            .projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let on = i == self.active_project;
                let group = SharedString::from(format!("project-tab-{i}"));
                // L'attente se dit par le badge ; un projet en arrière-plan qui
                // travaille ou échoue garde un point.
                let tone = match p.activity {
                    Activity::Running if !on => Some(Tone::Running),
                    Activity::Failing => Some(Tone::Danger),
                    _ => None,
                };
                let hint = match p.waiting {
                    0 => format!("{} · {}", p.id, p.activity.label()),
                    1 => format!("{} · une décision t’attend", p.id),
                    n => format!("{} · {n} décisions t’attendent", p.id),
                };
                div()
                    .id(("project", i))
                    .occlude()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(7.))
                    .max_w(u(TAB_MAX_W))
                    .h(u(TAB_H))
                    .pl(u(sp::S5))
                    .pr(u(if closable { sp::S2 } else { sp::S5 }))
                    .rounded(u(radius::MD))
                    .border_1()
                    .border_color(theme::transparent())
                    .text_size(u(text::CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.))
                    .cursor_pointer()
                    .group(group.clone())
                    .map(|d| {
                        if on {
                            d.bg(theme::bg_hover()).border_color(theme::border_default()).text_color(theme::text_primary()).shadow(theme::shadow(1))
                        } else {
                            d.text_color(theme::text_secondary())
                                .when(menu_tab == Some(i), |d| d.bg(theme::bg_hover()))
                                .hover(|s| s.text_color(theme::text_primary()))
                        }
                    })
                    .active(|s| s.bg(theme::bg_active()))
                    .map(|d| match TAB_KEYS.get(i) {
                        Some(k) => d.tooltip(ui::tooltip_keys(hint.clone(), &["Ctrl", k])),
                        None => d.tooltip(ui::tooltip(hint.clone())),
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.switch_project(i, w, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &gpui_kit::MouseDownEvent, w, cx| {
                            cx.stop_propagation();
                            this.open_context_menu(MenuTarget::Project(i), e.position, w, cx);
                        }),
                    )
                    // Le clic du milieu ferme l'onglet, comme dans un navigateur.
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.request_close_project(i, w, cx);
                        }),
                    )
                    .when_some(tone, |d, t| d.child(ui::dot(Some(t), true)))
                    .child(div().min_w_0().truncate().child(p.name.clone()))
                    .when(p.waiting > 0, |d| {
                        d.child(ui::badge(p.waiting).h(u(TAB_BADGE)).min_w(u(TAB_BADGE)).px(u(5.)).text_size(u(text::XS)))
                    })
                    // Fermer l'onglet (au survol) : ses agents s'arrêtent ; le dernier reste.
                    .when(closable, |d| {
                        d.child(
                            ui::icon_button_sized(("project-close", i), IconName::Close, "Fermer ce projet", 20., 10.)
                                .invisible()
                                .group_hover(group.clone(), |s| s.visible())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.request_close_project(i, w, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        // Un projet en cours d'ouverture tient sa place.
        if let Some((root, name)) = &self.opening {
            projects.push(
                div()
                    .id("project-opening")
                    .occlude()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(sp::S4))
                    .max_w(u(TAB_MAX_W))
                    .h(u(TAB_H))
                    .px(u(sp::S6))
                    .text_size(u(text::SM))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_tertiary())
                    .tooltip(ui::tooltip(format!("Ouverture de {}", root.display())))
                    .child(ui::running_dot("project-opening-dot", true))
                    .child(div().min_w_0().truncate().child(format!("{name} · ouverture…")))
                    .into_any_element(),
            );
        }

        let (bell_icon, bell_hint) = match (self.dnd, waiting_all) {
            (true, _) => (IconName::BellOff, "Ne pas déranger : notifications coupées".to_owned()),
            (false, 0) => (IconName::Bell, "Rien ne t’attend".to_owned()),
            (false, 1) => (IconName::Bell, "Une décision t’attend".to_owned()),
            (false, n) => (IconName::Bell, format!("{n} décisions t’attendent")),
        };

        let mac = cfg!(target_os = "macos");
        div()
            .id("title-bar")
            .window_control_area(WindowControlArea::Drag)
            // macOS ne lit pas les zones de Windows : la barre déplace la
            // fenêtre elle-même, et un double-clic l'agrandit, comme ailleurs sur Mac.
            .when(mac, |bar| {
                bar.on_mouse_down(gpui_kit::MouseButton::Left, |event, window, _| {
                    if event.click_count >= 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                })
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S7))
            .h(u(TITLE_BAR_H))
            .px(u(sp::S4))
            // Les trois boutons de macOS, à gauche, avant la tuile Z.
            .when(mac, |bar| bar.pl(gpui_kit::px(MAC_TRAFFIC_LIGHTS_W)))
            .bg(theme::bg_chrome())
            .border_b_1()
            .border_color(theme::border_subtle())
            // Début : la tuile Z (menu de l'app), les onglets, ouvrir un projet.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(u(0.))
                    .min_w_0()
                    .items_center()
                    .child(logo_tile(self.menu_open, cx))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                        .gap(u(sp::S3))
                        .ml(u(sp::S3))
                        .child(
                            // La piste : les projets côte à côte dans un creux bordé.
                            div()
                                .flex()
                                .min_w_0()
                                .overflow_hidden()
                            .items_center()
                            .gap(u(sp::S1))
                            .p(u(sp::S1))
                                .rounded(u(radius::LG))
                                .bg(theme::bg_panel())
                                .border_1()
                                .border_color(theme::border_subtle())
                            .children(projects),
                        )
                            .child(
                                div()
                                    .id("open-project")
                                    .occlude()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(u(size::CONTROL))
                                    .rounded(u(radius::MD))
                                    .cursor_pointer()
                                    .group(ui::HOVER)
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active()))
                                    .tooltip(ui::tooltip_keys("Ouvrir un projet (ou dépose son dossier sur la fenêtre)", &["Ctrl", "O"]))
                                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::OpenProject, w, cx)))
                                    .child(ui::icon_hover(IconName::Plus, 16., theme::text_tertiary(), theme::text_primary())),
                            ),
                    ),
            )
            // Centre : la recherche ouvre la palette.
            .child(
                div()
                    .id("search")
                    .occlude()
                    .flex()
                    .flex_shrink(1.)
                    .items_center()
                    .gap(u(sp::S5))
                    .w(u(SEARCH_W))
                    .min_w(u(240.))
                    .h(u(SEARCH_H))
                    .pl(u(sp::S6))
                    .pr(u(sp::S3))
                    .gap(u(sp::S4))
                    .rounded(u(radius::LG))
                    .bg(theme::bg_panel())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_color(theme::text_tertiary())
                    .text_size(u(text::CONTROL))
                    .line_height(relative(1.))
                    .cursor_pointer()
                    .group(ui::HOVER)
                    .hover(|s| s.bg(theme::bg_raised()).border_color(theme::border_default()).text_color(theme::text_secondary()))
                    .active(|s| s.bg(theme::bg_hover()))
                    .tooltip(ui::tooltip_keys("Rechercher une intention, une commande", &["Ctrl", "K"]))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::TogglePalette, w, cx)))
                    .child(ui::icon_hover(IconName::Search, 14., theme::text_tertiary(), theme::text_secondary()))
                    .child(div().flex_1().min_w_0().truncate().child("Rechercher une intention, une commande…"))
                    .child(ui::kbd_group(&["Ctrl", "K"])),
            )
            // Fin : la cloche, le profil, les contrôles de fenêtre.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(u(0.))
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .justify_end()
                    .gap(u(sp::S2))
                    .child(
                        div()
                            .id("bell")
                            .occlude()
                            .relative()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(u(size::CONTROL))
                            .rounded(u(radius::MD))
                            .cursor_pointer()
                            .group(ui::HOVER)
                            .when(self.bell_open, |d| d.bg(theme::bg_active()))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active()))
                            .tooltip(ui::tooltip_keys(bell_hint, &["Ctrl", "J"]))
                            .on_click(cx.listener(|this, _, w, cx| this.toggle_bell(w, cx)))
                            .child(ui::icon_hover(bell_icon, 16., theme::text_secondary(), theme::text_primary()))
                            // Le point ambre : quelque chose t'attend.
                            .when(waiting_all > 0 && !self.dnd, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(u(4.))
                                        .right(u(5.))
                                        .size(u(9.))
                                        .rounded_full()
                                        .border(u(2.))
                                        .border_color(theme::bg_chrome())
                                        .bg(Tone::Attention.solid()),
                                )
                            }),
                    )
                    // Le profil n'est qu'une indication : pas de clic, une infobulle.
                    .child(
                        div()
                            .id("profile")
                            .occlude()
                            .flex()
                            .mx(u(sp::S3))
                            .tooltip(ui::tooltip(format!("Connecté en tant que {}", self.snapshot.me.name)))
                            .child(ui::avatar(&self.snapshot.me.initials, 24.).text_color(theme::identity_human_fg())),
                    )
                    // Sur Mac, les boutons de la fenêtre sont ceux du système, à gauche.
                    .when(!mac, |d| {
                        d.child(window_button("win-min", WindowControlArea::Min, WindowGlyph::Minimize, "Réduire"))
                            .child(window_button(
                                "win-max",
                                WindowControlArea::Max,
                                if maximized { WindowGlyph::Restore } else { WindowGlyph::Maximize },
                                if maximized { "Restaurer" } else { "Agrandir" },
                            ))
                            .child(window_button("win-close", WindowControlArea::Close, WindowGlyph::Close, "Fermer : Atlas Editor continue en arrière-plan"))
                    }),
            )
    }
}

/// La place des trois boutons de macOS (fermer, réduire, agrandir), en px
/// réels : ils ne suivent pas le zoom d'Atlas Editor.
const MAC_TRAFFIC_LIGHTS_W: f32 = 80.;

/// Le logo et son chevron (`.ui-tbm-app`) : la porte du menu de l'app.
fn logo_tile(open: bool, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .id("app-menu-button")
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(3.))
        .h(u(32.))
        .pl(u(5.))
        .pr(u(sp::S3))
        .rounded(u(radius::LG))
        .cursor_pointer()
        .group(ui::HOVER)
        .when(open, |d| d.bg(theme::bg_hover()))
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip_keys("Menu d’Atlas Editor", &["Alt"]))
        .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAppMenu, w, cx)))
        .child(ui::logo(22.))
        .child(ui::icon_hover(IconName::ChevronDown, 12., theme::text_tertiary(), theme::text_secondary()))
}

/// Bouton de fenêtre : zone native (Windows gère le clic et l'accrochage),
/// discret (28 px). Fermer prend la teinte du danger au survol.
fn window_button(id: &'static str, area: WindowControlArea, glyph: WindowGlyph, hint: &'static str) -> impl IntoElement {
    let close = glyph == WindowGlyph::Close;
    let hover_color = if close { Tone::Danger.text() } else { theme::text_primary() };
    div()
        .id(id)
        .window_control_area(area)
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(WIN_BUTTON_W))
        .rounded(u(radius::MD))
        .group(ui::HOVER)
        .map(|d| {
            if close {
                d.hover(|s| s.bg(Tone::Danger.subtle())).active(|s| s.bg(Tone::Danger.border()))
            } else {
                d.hover(|s| s.bg(theme::bg_hover())).active(|s| s.bg(theme::bg_active()))
            }
        })
        .tooltip(ui::tooltip(hint))
        .child(
            svg()
                .path(window_glyph_path(glyph))
                .size(u(sp::S5))
                .text_color(theme::text_tertiary())
                .group_hover(ui::HOVER, move |s| s.text_color(hover_color)),
        )
}
