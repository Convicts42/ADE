//! ZTitleBar : sans cadre ni menus d'OS. Logo (menu de l'app), projets dans
//! une piste, recherche au centre, contrôles de fenêtre.
//!
//! Le fond est une zone de déplacement native (double-clic pour agrandir,
//! accrochage Windows) ; les boutons de fenêtre sont des zones natives aussi,
//! donc le menu d'accrochage de Windows 11 s'ouvre au survol d'« Agrandir ».
//! Tout élément cliquable de la barre doit masquer la zone de déplacement
//! (`occlude`), sinon Windows le prendrait pour la barre elle-même.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, Window, WindowControlArea, div, relative, svg};
use zyvro_core::model::Activity;
use zyvro_core::{Action, IconName};

use crate::assets::{WindowGlyph, window_glyph_path};
use crate::theme::{self, Tone, leading, radius, size, sp, text, u};
use crate::ui;
use crate::workspace::Workspace;

/// Hauteur de la barre de titre : les calques qui en partent s'ouvrent dessous.
pub(crate) const TITLE_BAR_H: f32 = 44.0;

/// Largeur maximale d'un onglet de projet : au-delà, le nom se coupe.
const TAB_MAX_W: f32 = 200.0;

/// Les touches des huit premiers onglets.
const TAB_KEYS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

impl Workspace {
    pub(crate) fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let maximized = window.is_maximized();
        let (bell, bell_hint) = if self.dnd {
            (IconName::BellOff, "Réactiver les notifications")
        } else {
            (IconName::Bell, "Ne pas déranger")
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
                let tone = match p.activity {
                    Activity::Idle => None,
                    Activity::Running => Some(Tone::Running),
                    Activity::Waiting => Some(Tone::Attention),
                    Activity::Failing => Some(Tone::Danger),
                };
                let hint = format!("{} · {}", p.id, p.activity.label());
                div()
                    .id(("project", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(sp::S3))
                    .max_w(u(TAB_MAX_W))
                    .h(u(size::CONTROL_SM + sp::S1))
                    .pl(u(sp::S5))
                    .pr(u(if closable { sp::S2 } else { sp::S5 }))
                    .rounded(u(radius::MD))
                    .text_size(u(text::CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(leading::TIGHT))
                    .cursor_pointer()
                    .group(group.clone())
                    .map(|d| {
                        if on {
                            d.bg(theme::bg_selected()).text_color(theme::text_primary())
                        } else {
                            d.text_color(theme::text_secondary()).hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        }
                    })
                    .active(|s| s.bg(theme::bg_active()))
                    .map(|d| match TAB_KEYS.get(i) {
                        Some(k) => d.tooltip(ui::tooltip_keys(hint.clone(), &["Ctrl", k])),
                        None => d.tooltip(ui::tooltip(hint.clone())),
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.switch_project(i, w, cx)))
                    .child(ui::dot(tone, true))
                    .child(div().min_w_0().truncate().child(p.name.clone()))
                    .when(p.waiting > 0, |d| d.child(ui::badge(p.waiting)))
                    // Fermer l'onglet : ses agents s'arrêtent ; le dernier reste.
                    .when(closable, |d| {
                        d.child(
                            ui::icon_button_sized(("project-close", i), IconName::Close, "Fermer ce projet", sp::S7, 10.)
                                .when(!on, |b| b.invisible().group_hover(group.clone(), |s| s.visible()))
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
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(sp::S3))
                    .max_w(u(TAB_MAX_W))
                    .h(u(size::CONTROL_SM + sp::S1))
                    .px(u(sp::S5))
                    .text_size(u(text::CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(leading::TIGHT))
                    .text_color(theme::text_tertiary())
                    .tooltip(ui::tooltip(format!("Ouverture de {}", root.display())))
                    .child(ui::running_dot("project-opening-dot", true))
                    .child(div().min_w_0().truncate().child(format!("{name} · ouverture…")))
                    .into_any_element(),
            );
        }

        div()
            .id("title-bar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S7))
            .h(u(TITLE_BAR_H))
            .pl(u(sp::S4))
            .bg(theme::bg_chrome())
            .border_b_1()
            .border_color(theme::border_subtle())
            // Début : menu de l'app, piste des projets, ouvrir un projet.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(u(0.))
                    .min_w_0()
                    .items_center()
                    .gap(u(sp::S3))
                    .child(
                        div()
                            .id("app-menu-button")
                            .occlude()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(u(sp::S1))
                            .h(u(size::ROW))
                            .pl(u(sp::S2))
                            .pr(u(sp::S3))
                            .rounded(u(radius::LG))
                            .text_color(theme::text_tertiary())
                            .cursor_pointer()
                            .group(ui::HOVER)
                            .when(self.menu_open, |d| d.bg(theme::bg_active()))
                            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_secondary()))
                            .active(|s| s.bg(theme::bg_active()))
                            .tooltip(ui::tooltip_keys("Menu de Zyvro", &["Alt"]))
                            .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAppMenu, w, cx)))
                            .child(ui::logo(22.))
                            .child(ui::icon_hover(IconName::ChevronDown, 12., theme::text_tertiary(), theme::text_secondary())),
                    )
                    .child(
                        div()
                            .id("projects")
                            .occlude()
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
                        ui::icon_button_keys("open-project", IconName::Plus, "Ouvrir un projet", &["Ctrl", "O"])
                            .occlude()
                            .on_click(cx.listener(|this, _, w, cx| this.run(Action::OpenProject, w, cx))),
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
                    .gap(u(sp::S4))
                    .w(u(480.))
                    .min_w(u(240.))
                    .h(u(size::ROW))
                    .pl(u(sp::S6))
                    .pr(u(sp::S3))
                    .rounded(u(radius::LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_panel())
                    .text_color(theme::text_tertiary())
                    .text_size(u(text::CONTROL))
                    .cursor_pointer()
                    .group(ui::HOVER)
                    .hover(|s| s.border_color(theme::border_default()).bg(theme::bg_raised()).text_color(theme::text_secondary()))
                    .active(|s| s.bg(theme::bg_hover()))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::TogglePalette, w, cx)))
                    .child(ui::icon_hover(IconName::Search, 14., theme::text_tertiary(), theme::text_secondary()))
                    .child(div().flex_1().min_w_0().truncate().child("Rechercher une intention, une commande…"))
                    .child(ui::kbd_group(&["Ctrl", "K"])),
            )
            // Fin : notifications, profil, contrôles de fenêtre.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_basis(u(0.))
                    .min_w_0()
                    .items_center()
                    .justify_end()
                    .gap(u(sp::S2))
                    .child(
                        ui::icon_button("bell", bell, bell_hint)
                            .occlude()
                            .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx))),
                    )
                    // Le profil n'est qu'une indication : pas de clic, une infobulle.
                    .child(
                        div()
                            .id("profile")
                            .occlude()
                            .flex()
                            .p(u(sp::S1))
                            .rounded_full()
                            .tooltip(ui::tooltip(format!("Connecté en tant que {}", self.snapshot.me.name)))
                            .child(ui::avatar(&self.snapshot.me.initials, 20.)),
                    )
                    .child(div().w(u(1.)).h(u(sp::S7)).mx(u(sp::S3)).bg(theme::border_subtle()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S1))
                            .pr(u(sp::S4))
                            .child(window_button("win-min", WindowControlArea::Min, WindowGlyph::Minimize, "Réduire"))
                            .child(window_button(
                                "win-max",
                                WindowControlArea::Max,
                                if maximized { WindowGlyph::Restore } else { WindowGlyph::Maximize },
                                if maximized { "Restaurer" } else { "Agrandir" },
                            ))
                            .child(window_button("win-close", WindowControlArea::Close, WindowGlyph::Close, "Fermer : Zyvro continue en arrière-plan")),
                    ),
            )
    }
}

/// Bouton de fenêtre : zone native (Windows gère le clic et l'accrochage).
/// Fermer prend la teinte du danger au survol.
fn window_button(id: &'static str, area: WindowControlArea, glyph: WindowGlyph, hint: &'static str) -> impl IntoElement {
    let close = glyph == WindowGlyph::Close;
    let hover_color = if close { Tone::Danger.text() } else { theme::text_primary() };
    let frame = if close {
        // Même cadre que `ui::icon_button_frame`, survol teinté du danger.
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(u(radius::MD))
            .group(ui::HOVER)
            .hover(|s| s.bg(Tone::Danger.subtle()))
            .active(|s| s.bg(Tone::Danger.subtle()))
            .tooltip(ui::tooltip(hint))
    } else {
        ui::icon_button_frame(id, hint).rounded(u(radius::MD))
    };
    frame
        .window_control_area(area)
        .occlude()
        .size(u(size::CONTROL))
        .child(
            svg()
                .path(window_glyph_path(glyph))
                .size(u(sp::S5))
                .text_color(theme::text_tertiary())
                .group_hover(ui::HOVER, move |s| s.text_color(hover_color)),
        )
}
