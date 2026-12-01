//! Les écrans, assemblés à partir des composants du design system et
//! alimentés par le moteur.

mod agents;
mod costs;
mod gateway;
mod knowledge;
mod needs_you;
mod settings;
mod tasks;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, SharedString, div, relative};
use zyvro_core::{Destination, IconName};

use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn render_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let dest = self.route;
        let body = match dest {
            Destination::Gateway => self.render_gateway(cx),
            Destination::NeedsYou => self.render_needs_you(cx),
            Destination::Tasks => self.render_tasks(cx),
            Destination::Agents => self.render_agents(cx),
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

/// ZEmpty : un état vide qui dit quoi faire, sans dramatiser.
pub(crate) fn empty_state(icon: IconName, tone: Option<Tone>, title: &str, text: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(12.))
        .min_h(u(240.))
        .p(u(28.))
        .rounded(u(8.))
        .border_1()
        .border_dashed()
        .border_color(theme::border_default())
        .child(ui::tile(icon, 40., 20., tone))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(4.))
                .child(div().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
                .child(
                    div()
                        .max_w(u(420.))
                        .text_size(u(12.))
                        .text_color(theme::text_secondary())
                        .text_center()
                        .child(text.to_owned()),
                ),
        )
}

/// Titre de section avec un compteur discret.
pub(crate) fn section_title(title: &str, count: Option<usize>) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(u(8.))
        .child(div().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
        .when_some(count, |d, n| d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child(n.to_string())))
}

pub(crate) fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(theme::FONT_MONO).text_size(u(11.)).text_color(theme::text_tertiary()).child(text.into())
}
