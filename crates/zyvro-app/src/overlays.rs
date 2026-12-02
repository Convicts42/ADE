//! Ce qui passe au-dessus : le menu de l'app (derrière le logo), les messages
//! éphémères et la confirmation de fermeture d'un projet.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, MouseButton, SharedString, div, relative};
use zyvro_core::command;
use zyvro_core::{Action, IconName};

use crate::theme::{self, Tone, leading, sp, text, u};
use crate::title_bar::TITLE_BAR_H;
use crate::ui::{self, ButtonKind, Lead};
use crate::workspace::Workspace;

/// Commandes du menu de l'app (identifiants du registre), `None` pour un séparateur.
const MENU: &[Option<&str>] = &[
    Some("zyvro_intent_new"),
    Some("zyvro_project_open"),
    Some("zyvro_palette"),
    None,
    Some("zyvro_zoom_in"),
    Some("zyvro_zoom_out"),
    Some("zyvro_zoom_reset"),
    None,
    Some("zyvro_go_settings"),
    Some("zyvro_notifications_toggle"),
    None,
    Some("zyvro_quit"),
];

impl Workspace {
    pub(crate) fn render_app_menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items: Vec<AnyElement> = MENU
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| match entry {
                None => Some(ui::hdivider().my(u(sp::S2)).into_any_element()),
                Some(id) => command::by_id(&self.commands, id).map(|cmd| {
                    let action = cmd.action;
                    let checked = action == Action::ToggleDoNotDisturb && self.dnd;
                    ui::list_row(("menu", i), Lead::Icon(cmd.icon), cmd.title.clone(), false)
                        .h(u(theme::size::ROW_COMPACT))
                        .on_click(cx.listener(move |this, _, w, cx| this.run(action, w, cx)))
                        .when(checked, |d| d.child(ui::icon(IconName::Check, 14., Tone::Accent.text())))
                        .when(!cmd.keys.is_empty(), |d| d.child(ui::kbd_group(&cmd.keys)))
                        .into_any_element()
                }),
            })
            .collect();

        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("menu-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        cx.notify();
                    })),
            )
            .child(ui::fade_in(
                "app-menu-fade",
                ui::floating(2)
                    .id("app-menu")
                    .occlude()
                    .absolute()
                    .top(u(TITLE_BAR_H))
                    .left(u(sp::S4))
                    .w(u(288.))
                    .flex()
                    .flex_col()
                    .p(u(sp::S2))
                    .child(div().px(u(sp::S4)).pt(u(sp::S3)).pb(u(sp::S2)).child(ui::label("Zyvro")))
                    .children(items),
            ))
    }

    /// Les messages éphémères, empilés en bas à droite (trois au plus, le plus
    /// récent en bas). Un clic en ferme un.
    pub(crate) fn render_toasts(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let toasts: Vec<AnyElement> = self
            .toasts
            .iter()
            .map(|toast| {
                let id = toast.id;
                let tone = toast.tone.tone();
                ui::fade_in(
                    SharedString::from(format!("toast-fade-{id}")),
                    div()
                        .id(SharedString::from(format!("toast-{id}")))
                        .occlude()
                        .w_full()
                        .flex()
                        .gap(u(sp::S6))
                        .items_start()
                        .p(u(sp::S6))
                        .rounded(u(theme::radius::LG))
                        .bg(theme::bg_raised())
                        .border_1()
                        .border_color(tone.border())
                        .shadow(theme::shadow(2))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active()))
                        .on_click(cx.listener(move |this, _, _, cx| this.close_toast(id, cx)))
                        // 1 px : l'icône se cale sur la première ligne du titre.
                        .child(div().pt(u(1.)).child(ui::icon(toast.tone.icon(), 16., tone.text())))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(u(sp::S1))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(toast.title.clone()))
                                .when(!toast.text.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(u(text::SM))
                                            .line_height(relative(leading::NORMAL))
                                            .text_color(theme::text_secondary())
                                            .child(toast.text.clone()),
                                    )
                                }),
                        )
                        .child(
                            ui::icon_button(SharedString::from(format!("toast-close-{id}")), IconName::Close, "Fermer")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_toast(id, cx);
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();
        div()
            .absolute()
            .right(u(sp::S7))
            .bottom(u(sp::S7))
            .w(u(380.))
            .flex()
            .flex_col()
            .gap(u(sp::S4))
            .children(toasts)
    }

    /// Fermer un projet où des agents travaillent : ils s'arrêtent avec lui,
    /// donc on demande. Échap annule, Entrée confirme.
    pub(crate) fn render_confirm_close(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let index = self.confirm_close.as_ref().and_then(|root| self.slots.iter().position(|s| &s.root == root));
        let name = index.map_or_else(String::new, |i| self.slots[i].name.clone());
        let agents = index.map_or(0, |i| self.agents_in(i));
        let body = format!(
            "{} : {} avec lui. Son journal garde tout.",
            if agents > 1 { format!("{agents} agents y travaillent") } else { "Un agent y travaille".to_owned() },
            if agents > 1 { "ils s’arrêtent" } else { "il s’arrête" },
        );

        div()
            .id("confirm-close-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme::bg_overlay())
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_close = None;
                cx.notify();
            }))
            .child(ui::fade_in(
                "confirm-close-fade",
                ui::card()
                    .id("confirm-close")
                    .shadow(theme::shadow(3))
                    .w(u(420.))
                    .flex()
                    .flex_col()
                    .gap(u(sp::S7))
                    .p(u(sp::S9))
                    // Un clic dans le dialogue n'atteint pas le voile, qui l'annulerait.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(u(sp::S6))
                            .child(ui::tile(IconName::Alert, 32., 16., Some(Tone::Attention)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(u(sp::S2))
                                    .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child(format!("Fermer {name} ?")))
                                    .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child(body)),
                            ),
                    )
                    .child(
                        ui::actions([
                            ui::button("confirm-close-cancel", "Annuler", ButtonKind::Secondary, Some("Échap"), false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_close = None;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            ui::button("confirm-close-ok", "Fermer et arrêter les agents", ButtonKind::Danger, Some("⏎"), false)
                                .on_click(cx.listener(|this, _, w, cx| this.confirm_close_project(w, cx)))
                                .into_any_element(),
                        ])
                        .justify_end(),
                    ),
            ))
    }
}
