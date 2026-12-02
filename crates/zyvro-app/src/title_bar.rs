//! ZTitleBar : sans cadre ni menus d'OS. Logo (menu de l'app), projets dans
//! une piste, recherche au centre, contrôles de fenêtre.
//!
//! Le fond est une zone de déplacement native (double-clic pour agrandir,
//! accrochage Windows) ; les boutons de fenêtre sont des zones natives aussi,
//! donc le menu d'accrochage de Windows 11 s'ouvre au survol d'« Agrandir ».
//! Tout élément cliquable de la barre doit masquer la zone de déplacement
//! (`occlude`), sinon Windows le prendrait pour la barre elle-même.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Window, WindowControlArea, div, relative, svg,
};
use zyvro_core::model::Activity;
use zyvro_core::{Action, IconName};

use crate::assets::{WindowGlyph, window_glyph_path};
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::{Workspace, icon_button};

impl Workspace {
    pub(crate) fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let maximized = window.is_maximized();
        let bell = if self.dnd {
            IconName::BellOff
        } else {
            IconName::Bell
        };

        let closable = self.snapshot.projects.len() > 1;
        let projects: Vec<AnyElement> = self
            .snapshot
            .projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let on = i == self.active_project;
                let group = gpui_kit::SharedString::from(format!("project-tab-{i}"));
                let tone = match p.activity {
                    Activity::Idle => None,
                    Activity::Running => Some(Tone::Running),
                    Activity::Waiting => Some(Tone::Attention),
                    Activity::Failing => Some(Tone::Danger),
                };
                div()
                    .id(("project", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(7.))
                    .h(u(26.))
                    .px(u(10.))
                    .rounded(u(6.))
                    .text_size(u(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.))
                    .cursor_pointer()
                    .group(group.clone())
                    .map(|d| {
                        if on {
                            d.bg(theme::bg_hover())
                                .text_color(theme::text_primary())
                                .border_1()
                                .border_color(theme::border_default())
                        } else {
                            d.text_color(theme::text_secondary())
                                .hover(|s| s.text_color(theme::text_primary()))
                        }
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.switch_project(i, w, cx)))
                    .child(ui::dot(tone, true))
                    .child(p.name.clone())
                    .when(p.waiting > 0, |d| d.child(ui::badge(p.waiting)))
                    // Fermer l'onglet : ses agents s'arrêtent ; le dernier reste.
                    .when(closable, |d| {
                        d.child(
                            div()
                                .id(("project-close", i))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(u(16.))
                                .rounded(u(4.))
                                .invisible()
                                .group_hover(group.clone(), |s| s.visible())
                                .hover(|s| s.bg(theme::bg_raised()))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.close_project(i, w, cx);
                                }))
                                .child(ui::icon(IconName::Close, 10., theme::text_tertiary())),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .id("title-bar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_none()
            .items_center()
            .gap(u(16.))
            .h(u(44.))
            .pl(u(8.))
            .bg(theme::bg_app())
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
                    .gap(u(6.))
                    .child(
                        div()
                            .id("app-menu-button")
                            .occlude()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(u(3.))
                            .h(u(32.))
                            .pl(u(5.))
                            .pr(u(6.))
                            .rounded(u(8.))
                            .text_color(theme::text_tertiary())
                            .cursor_pointer()
                            .group(ui::HOVER)
                            .when(self.menu_open, |d| d.bg(theme::bg_hover()))
                            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_secondary()))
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
                            .gap(u(2.))
                            .p(u(2.))
                            .rounded(u(8.))
                            .bg(theme::bg_panel())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .children(projects),
                    )
                    .child(
                        icon_button("open-project")
                            .occlude()
                            .on_click(cx.listener(|this, _, w, cx| this.run(Action::OpenProject, w, cx)))
                            .child(ui::icon_hover(IconName::Plus, 14., theme::text_secondary(), theme::text_primary())),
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
                    .gap(u(8.))
                    .w(u(480.))
                    .min_w(u(240.))
                    .h(u(32.))
                    .pl(u(12.))
                    .pr(u(6.))
                    .rounded(u(8.))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_panel())
                    .text_color(theme::text_tertiary())
                    .text_size(u(12.5))
                    .cursor_pointer()
                    .group(ui::HOVER)
                    .hover(|s| s.border_color(theme::border_default()).bg(theme::bg_raised()).text_color(theme::text_secondary()))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::TogglePalette, w, cx)))
                    .child(ui::icon_hover(IconName::Search, 14., theme::text_tertiary(), theme::text_secondary()))
                    .child(div().flex_1().min_w_0().truncate().child("Rechercher, commander, rejoindre un agent"))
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
                    .gap(u(4.))
                    .child(
                        icon_button("bell")
                            .occlude()
                            .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
                            .child(ui::icon_hover(bell, 14., theme::text_secondary(), theme::text_primary())),
                    )
                    .child(
                        div()
                            .id("profile")
                            .occlude()
                            .flex()
                            .p(u(2.))
                            .rounded_full()
                            .cursor_pointer()
                            .child(ui::avatar(&self.snapshot.me.initials, 20.)),
                    )
                    .child(div().w(u(1.)).h(u(16.)).mx(u(6.)).bg(theme::border_subtle()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(2.))
                            .pr(u(8.))
                            .child(window_button("win-min", WindowControlArea::Min, WindowGlyph::Minimize))
                            .child(window_button(
                                "win-max",
                                WindowControlArea::Max,
                                if maximized { WindowGlyph::Restore } else { WindowGlyph::Maximize },
                            ))
                            .child(window_button("win-close", WindowControlArea::Close, WindowGlyph::Close)),
                    ),
            )
    }
}

/// Bouton de fenêtre : zone native (Windows gère le clic et l'accrochage).
fn window_button(id: &'static str, area: WindowControlArea, glyph: WindowGlyph) -> impl IntoElement {
    let close = glyph == WindowGlyph::Close;
    let hover_color = if close { Tone::Danger.text() } else { theme::text_primary() };
    let hover_bg = if close { Tone::Danger.subtle() } else { theme::bg_hover() };
    div()
        .id(id)
        .window_control_area(area)
        .occlude()
        .group(ui::HOVER)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(28.))
        .rounded(u(6.))
        .hover(move |s| s.bg(hover_bg))
        .child(
            svg()
                .path(window_glyph_path(glyph))
                .size(u(10.))
                .text_color(theme::text_tertiary())
                .group_hover(ui::HOVER, move |s| s.text_color(hover_color)),
        )
}
