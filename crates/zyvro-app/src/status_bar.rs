//! ZStatusBar : la barre d'état qui résume tout, en une ligne. Ce qui n'est
//! pas mesuré n'y apparaît pas.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, FontWeight, Stateful, div};
use zyvro_core::cost::format_tokens;
use zyvro_core::model::{BuildState, Level, Usage};
use zyvro_core::{Action, Destination, IconName};

use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

fn item(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .h(u(24.))
        .px(u(8.))
        .text_size(u(11.5))
        .text_color(theme::text_secondary())
        .whitespace_nowrap()
        .cursor_pointer()
        .group(ui::HOVER)
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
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
        let (notif_icon, notif_label) =
            if self.dnd { (IconName::BellOff, "Ne pas déranger") } else { (IconName::Bell, "Ciblées") };
        let has_repo_info = snap.branch.is_some() || snap.build.is_some();

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(u(24.))
            .px(u(4.))
            .overflow_hidden()
            .bg(theme::bg_panel())
            .border_t_1()
            .border_color(theme::border_subtle())
            .when_some(snap.branch.clone(), |bar, branch| {
                bar.child(
                    item("sb-branch")
                        .child(ui::icon_hover(IconName::Branch, 12., theme::text_secondary(), theme::text_primary()))
                        .child(branch)
                        .when_some(snap.ahead.filter(|n| *n > 0), |d, n| {
                            d.child(div().text_color(theme::text_tertiary()).child(format!("↑{n}")))
                        }),
                )
            })
            .when_some(snap.build.clone(), |bar, build| bar.child(build_item(&build)))
            .when(has_repo_info, |bar| bar.child(ui::vdivider().my(u(6.)).mx(u(4.))))
            .child(
                item("sb-agents")
                    .on_click(cx.listener(go(Destination::Atelier)))
                    .child(ui::dot((snap.agents_active > 0).then_some(Tone::Running), true))
                    .child(agents_label),
            )
            .when(snap.waiting > 0, |bar| {
                bar.child(
                    item("sb-waiting")
                        .text_color(Tone::Attention.text())
                        .font_weight(FontWeight::SEMIBOLD)
                        .on_click(cx.listener(|this, _, w, cx| this.open_waiting(w, cx)))
                        .child(ui::dot(Some(Tone::Attention), true))
                        .child(waiting_label),
                )
            })
            .when(!snap.online, |bar| {
                bar.child(
                    item("sb-offline")
                        .text_color(Tone::Drift.text())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(ui::icon(IconName::Offline, 12., Tone::Drift.text()))
                        .child("Hors ligne · agents en pause, rien n’est perdu"),
                )
            })
            .child(div().flex_1().min_w(u(8.)))
            .when_some(snap.usage.clone(), |bar, usage| {
                bar.children(usage_items(&usage, cx)).child(ui::vdivider().my(u(6.)).mx(u(4.)))
            })
            .child(
                item("sb-notifications")
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
                    .child(ui::icon_hover(notif_icon, 12., theme::text_secondary(), theme::text_primary()))
                    .child(notif_label),
            )
            .child(
                item("sb-zoom")
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomReset, w, cx)))
                    .child(format!("{} %", self.zoom.percent())),
            )
    }
}

fn build_item(build: &BuildState) -> Stateful<Div> {
    let (icon, tone) = match build {
        BuildState::Passed { .. } => (IconName::Cube, None),
        BuildState::Running { .. } => (IconName::Refresh, Some(Tone::Running)),
        BuildState::Failed { .. } => (IconName::Alert, Some(Tone::Danger)),
    };
    item("sb-build")
        .when_some(tone, |d, t| d.text_color(t.text()))
        .child(ui::icon_hover(icon, 12., tone.map_or(theme::text_secondary(), Tone::text), theme::text_primary()))
        .child(build.label())
}

fn usage_items(usage: &Usage, cx: &mut Context<Workspace>) -> Vec<Stateful<Div>> {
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
                .on_click(cx.listener(go(Destination::Costs)))
                .child(format!("{name} · {window}"))
                .child(ui::meter(percent, tone, 44., 0.8))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(5.))
                        .when_some(tone, |d, t| d.text_color(t.text()).font_weight(FontWeight::SEMIBOLD).child(ui::dot(Some(t), true)))
                        .child(format!("{percent} %")),
                ),
        );
    }
    items.push(
        item("sb-today")
            .on_click(cx.listener(go(Destination::Costs)))
            .child("Aujourd’hui")
            .child(format!("{} jetons", format_tokens(usage.today_tokens))),
    );
    items
}
