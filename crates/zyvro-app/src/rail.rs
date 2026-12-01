//! ZRail : six destinations, puis Réglages et le profil en bas.

use gpui_kit::prelude::*;
use gpui_kit::{Context, div};
use zyvro_core::{Action, Destination};

use crate::theme::{self, u};
use crate::ui;
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn render_rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let waiting = self.snapshot.waiting;
        let mut items = Vec::with_capacity(Destination::RAIL.len());
        for dest in Destination::RAIL {
            let badge = if dest == Destination::NeedsYou { waiting } else { 0 };
            items.push(self.rail_item(dest, badge, cx));
        }
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(u(4.))
            .w(u(52.))
            .py(u(8.))
            .bg(theme::bg_panel())
            .border_r_1()
            .border_color(theme::border_subtle())
            .children(items)
            .child(div().flex_1())
            .child(self.rail_item(Destination::Settings, 0, cx))
            .child(
                div()
                    .id("rail-profile")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(u(40.))
                    .rounded(u(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .child(ui::avatar(&self.snapshot.me.initials, 24.)),
            )
    }

    fn rail_item(&self, dest: Destination, badge: u32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = self.route == dest;
        div()
            .id(dest.slug())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(u(40.))
            .rounded(u(8.))
            .cursor_pointer()
            .group(ui::HOVER)
            .map(|d| {
                if on {
                    d.bg(theme::bg_hover()).text_color(theme::text_primary())
                } else {
                    d.text_color(theme::text_tertiary())
                }
            })
            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
            .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(u(-6.))
                        .top(u(10.))
                        .bottom(u(10.))
                        .w(u(2.))
                        .rounded(u(2.))
                        .bg(theme::focus_ring()),
                )
            })
            .child(ui::icon_hover(dest.icon(), 20., if on { theme::text_primary() } else { theme::text_tertiary() }, theme::text_primary()))
            .when(badge > 0, |d| {
                d.child(div().absolute().top(u(3.)).right(u(1.)).child(ui::badge(badge)))
            })
    }
}
