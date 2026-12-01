//! Ce qui passe au-dessus : le menu de l'app (derrière le logo) et les messages.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, MouseButton, div, relative};
use zyvro_core::command;
use zyvro_core::{Action, IconName};

use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::{Workspace, icon_button};

/// Commandes du menu de l'app, `None` pour un séparateur.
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
                None => Some(div().h(u(1.)).my(u(4.)).bg(theme::border_subtle()).into_any_element()),
                Some(id) => command::by_id(&self.commands, id).map(|cmd| {
                    let action = cmd.action;
                    let danger = action == Action::Quit;
                    let checked = action == Action::ToggleDoNotDisturb && self.dnd;
                    div()
                        .id(("menu", i))
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .h(u(28.))
                        .px(u(8.))
                        .rounded(u(5.))
                        .cursor_pointer()
                        .text_color(if danger { Tone::Danger.text() } else { theme::text_primary() })
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(move |this, _, w, cx| this.run(action, w, cx)))
                        .child(
                            div()
                                .flex()
                                .text_color(if danger { Tone::Danger.text() } else { theme::text_secondary() })
                                .child(ui::icon(cmd.icon, 14., if danger { Tone::Danger.text() } else { theme::text_secondary() })),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(cmd.title.clone()))
                        .when(checked, |d| {
                            d.child(div().text_color(Tone::Accent.text()).child(ui::icon(IconName::Check, 14., Tone::Accent.text())))
                        })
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
            .child(
                div()
                    .id("app-menu")
                    .occlude()
                    .absolute()
                    .top(u(40.))
                    .left(u(8.))
                    .w(u(288.))
                    .flex()
                    .flex_col()
                    .p(u(4.))
                    .rounded(u(10.))
                    .bg(theme::bg_raised())
                    .border_1()
                    .border_color(theme::border_default())
                    .shadow_lg()
                    .child(div().px(u(8.)).pt(u(6.)).pb(u(4.)).child(ui::label("Zyvro")))
                    .children(items),
            )
    }

    pub(crate) fn render_toast(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let toast = self.toast.as_ref()?;
        Some(
            div()
                .absolute()
                .right(u(16.))
                .bottom(u(16.))
                .w(u(380.))
                .flex()
                .gap(u(12.))
                .items_start()
                .pl(u(14.))
                .pr(u(12.))
                .py(u(12.))
                .rounded(u(10.))
                .bg(theme::bg_raised())
                .border_1()
                .border_color(theme::border_default())
                .shadow_lg()
                .child(div().pt(u(1.)).text_color(Tone::Accent.text()).child(ui::icon(IconName::Info, 16., Tone::Accent.text())))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(u(2.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(toast.title.clone()))
                        .child(
                            div()
                                .text_size(u(12.))
                                .line_height(relative(1.45))
                                .text_color(theme::text_secondary())
                                .child(toast.text.clone()),
                        ),
                )
                .child(
                    icon_button("toast-close")
                        .on_click(cx.listener(|this, _, _, cx| this.close_toast(cx)))
                        .child(ui::icon_hover(IconName::Close, 14., theme::text_secondary(), theme::text_primary())),
                ),
        )
    }
}
