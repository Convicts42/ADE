//! Les écrans, assemblés à partir des composants du design system et
//! alimentés par le moteur.

mod costs;
mod history;
mod knowledge;
mod settings;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, div, relative};
use zyvro_core::Destination;
use zyvro_core::cost::{QUOTA_WARN_PERCENT, UsageLimit};
use zyvro_core::model::Level;
use zyvro_core::text::{format_duration, format_moment};

use crate::theme::{self, Tone, leading, size, sp, text, u};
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
            .gap(u(sp::S9))
            .w_full()
            .min_h_full()
            .max_w(u(size::SCREEN))
            .mx_auto()
            .px(u(sp::S11))
            .py(u(sp::S10))
            .child(screen_header(dest))
            .child(body)
            .into_any_element()
    }
}

/// Le titre de l'écran et ce qu'il montre, en une ligne.
fn screen_header(dest: Destination) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S6))
        .child(ui::tile(dest.icon(), 32., 18., None))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .flex_1()
                .min_w_0()
                .child(div().text_size(u(text::LG)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(dest.label()))
                .child(div().truncate().text_size(u(text::SM)).text_color(theme::text_secondary()).child(dest.summary())),
        )
}

/// La teinte d'une jauge de limite : grise sous le seuil, orange puis rouge.
pub(crate) fn level_tone(percent: u8) -> Option<Tone> {
    match Level::of(percent) {
        Level::Calm => None,
        Level::Warn => Some(Tone::Drift),
        Level::Critical => Some(Tone::Danger),
    }
}

/// Le repère du seuil sur une jauge, en fraction.
pub(crate) fn warn_mark() -> f32 {
    f32::from(QUOTA_WARN_PERCENT) / 100.
}

/// Une limite d'abonnement en jauge : le même rendu sur Maintenant et sur Coûts.
/// `offset` (décalage de l'heure locale) : dit aussi le moment de la réinitialisation.
pub(crate) fn limit_meter(limit: &UsageLimit, now: u64, offset: Option<i32>) -> Div {
    let tone = if limit.exhausted() { Some(Tone::Danger) } else { level_tone(limit.percent) };
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .min_w_0()
        .child(ui::meter_head(format!("{} · {}", limit.provider.label(), limit.window_label()), format!("{} %", limit.percent), tone))
        .child(ui::meter_sized(limit.percent, tone, None, warn_mark(), true))
        .when_some(limit.resets_at, |d, r| {
            let left = format_duration(r.saturating_sub(now));
            d.child(ui::meta(match offset {
                Some(o) => format!("Réinitialisée {}, dans {left}", format_moment(r, now, o)),
                None => format!("Réinitialisée dans {left}"),
            }))
        })
}

pub(crate) use crate::ui::{empty_state, mono, section_title};
