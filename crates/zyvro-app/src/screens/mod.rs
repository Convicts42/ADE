//! Les écrans, assemblés à partir des composants du design system et
//! alimentés par le moteur.

mod costs;
mod history;
mod knowledge;
mod settings;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, relative};
use zyvro_core::Destination;

use crate::theme::{self, u};
use crate::ui;
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn render_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let crate::workspace::View::Screen(dest) = self.view else { return div().into_any_element() };
        let body = match dest {
            Destination::Atelier => self.render_atelier(cx),
            Destination::Knowledge => self.render_knowledge(cx),
            Destination::Settings => self.render_settings(cx),
            Destination::Costs => self.render_costs(cx),
        };
        div()
            .flex()
            .flex_col()
            .gap(u(24.))
            .w_full()
            .min_h_full()
            .max_w(u(1180.))
            .mx_auto()
            .px(u(40.))
            .py(u(32.))
            .child(screen_header(dest))
            .child(body)
            .into_any_element()
    }
}

fn screen_header(dest: Destination) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(u(14.))
        .child(ui::tile(dest.icon(), 32., 20., None))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(4.))
                .min_w_0()
                .child(div().text_size(u(20.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25)).child(dest.label()))
                .child(div().max_w(u(680.)).text_size(u(12.)).text_color(theme::text_secondary()).child(dest.summary())),
        )
}

pub(crate) use crate::ui::{empty_state, mono, section_title};
