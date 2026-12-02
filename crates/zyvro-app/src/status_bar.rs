//! ZStatusBar : la barre d'état qui résume tout, en une ligne. Ce qui n'est
//! pas mesuré n'y apparaît pas.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, FontWeight, Stateful, div};
use zyvro_core::cost::format_tokens;
use zyvro_core::model::{Level, Usage};
use zyvro_core::{Action, Destination, IconName};

use crate::theme::{self, Tone, radius, size, sp, text, u};
use crate::ui;
use crate::workspace::Workspace;

/// Un élément de la barre qui informe sans agir.
fn static_item(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .h(u(size::CONTROL_SM - sp::S2))
        .px(u(sp::S4))
        .rounded(u(radius::XS))
        .text_size(u(text::XS))
        .text_color(theme::text_secondary())
        .whitespace_nowrap()
}

/// Un élément cliquable : survol et pressé.
fn item(id: impl Into<ElementId>) -> Stateful<Div> {
    static_item(id)
        .cursor_pointer()
        .group(ui::HOVER)
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.bg(theme::bg_active()))
}

fn go(dest: Destination) -> impl Fn(&mut Workspace, &gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut Context<Workspace>) {
    move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)
}

impl Workspace {
    pub(crate) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let snap = &self.snapshot;
        let agents_label = match snap.agents_active {
            0 => "Aucun agent actif".to_owned(),
            1 => "1 agent actif".to_owned(),
            n => format!("{n} agents actifs"),
        };
        let waiting_label = match snap.waiting {
            1 => "1 attend ta décision".to_owned(),
            n => format!("{n} attendent ta décision"),
        };
        let (notif_icon, notif_label, notif_hint) = if self.dnd {
            (IconName::BellOff, "Ne pas déranger", "Aucune notification : clic pour les réactiver")
        } else {
            (IconName::Bell, "Notifications : importantes", "Décisions et réponses du manager te préviennent : clic pour couper")
        };
        let now = Destination::Atelier;

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(u(size::CONTROL_SM))
            .px(u(sp::S2))
            .overflow_hidden()
            .bg(theme::bg_chrome())
            .border_t_1()
            .border_color(theme::border_subtle())
            .font_features(theme::tabular())
            .when_some(snap.branch.clone(), |bar, branch| {
                bar.child(
                    static_item("sb-branch")
                        .tooltip(ui::tooltip("Branche du projet"))
                        .child(ui::icon(IconName::Branch, 12., theme::text_tertiary()))
                        .child(branch),
                )
                .child(ui::vdivider().my(u(sp::S3)).mx(u(sp::S2)))
            })
            .child(
                item("sb-agents")
                    .tooltip(ui::tooltip_keys("Voir qui travaille", now.keys()))
                    .on_click(cx.listener(go(now)))
                    .child(ui::dot((snap.agents_active > 0).then_some(Tone::Running), true))
                    .child(agents_label),
            )
            .when(snap.waiting > 0, |bar| {
                bar.child(
                    item("sb-waiting")
                        .text_color(Tone::Attention.text())
                        .font_weight(FontWeight::SEMIBOLD)
                        .tooltip(ui::tooltip("Ouvrir la première décision qui t’attend"))
                        .on_click(cx.listener(|this, _, w, cx| this.open_waiting(w, cx)))
                        .child(ui::dot(Some(Tone::Attention), true))
                        .child(waiting_label),
                )
            })
            .child(div().flex_1().min_w(u(sp::S4)))
            .when_some(snap.usage.clone(), |bar, usage| {
                bar.children(usage_items(&usage, cx)).child(ui::vdivider().my(u(sp::S3)).mx(u(sp::S2)))
            })
            .child(
                item("sb-notifications")
                    .tooltip(ui::tooltip(notif_hint))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
                    .child(ui::icon_hover(notif_icon, 12., theme::text_secondary(), theme::text_primary()))
                    .child(notif_label),
            )
            .child(
                item("sb-zoom")
                    .tooltip(ui::tooltip_keys("Zoom de l’interface : clic pour revenir à 100 %", &["Ctrl", "0"]))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomReset, w, cx)))
                    .child(format!("{} %", self.zoom.percent())),
            )
    }
}

fn usage_items(usage: &Usage, cx: &mut Context<Workspace>) -> Vec<Stateful<Div>> {
    let costs = Destination::Costs;
    let mut items = Vec::new();
    for (id, name, gauge) in [("sb-claude", "Claude", &usage.claude), ("sb-codex", "Codex", &usage.codex)] {
        let Some((window, percent)) = gauge else { continue };
        let percent = *percent;
        let tone = match Level::of(percent) {
            Level::Calm => None,
            Level::Warn => Some(Tone::Drift),
            Level::Critical => Some(Tone::Danger),
        };
        items.push(
            item(id)
                .tooltip(ui::tooltip_keys(format!("{name} : {percent} % de la limite ({window}) utilisés"), costs.keys()))
                .on_click(cx.listener(go(costs)))
                .child(format!("{name} · {window}"))
                .child(ui::meter(percent, tone, 44., 0.8))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S2))
                        .when_some(tone, |d, t| d.text_color(t.text()).font_weight(FontWeight::SEMIBOLD).child(ui::dot(Some(t), true)))
                        .child(format!("{percent} %")),
                ),
        );
    }
    items.push(
        item("sb-today")
            .tooltip(ui::tooltip_keys("Jetons consommés aujourd’hui par les agents", costs.keys()))
            .on_click(cx.listener(go(costs)))
            .child("Aujourd’hui")
            .child(format!("{} jetons", format_tokens(usage.today_tokens))),
    );
    items
}
