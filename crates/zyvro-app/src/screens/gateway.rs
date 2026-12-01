//! Passerelle : ce qui demande quelqu'un en haut, ce qui avance en dessous.
//! Quand rien ne bouge, tout va bien.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::work::{Intent, Stage, Task};
use zyvro_core::{Action, Destination, IconName};
use zyvro_engine::engine::now_ms;

use super::{empty_state, mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn render_gateway(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (decisions, intents, moving) = self.engine.read(|s| {
            let decisions: Vec<Decision> = s.open_decisions().cloned().collect();
            let intents: Vec<Intent> = s.open_intents().cloned().collect();
            let moving: Vec<Task> = s
                .tasks
                .values()
                .filter(|t| matches!(t.stage, Stage::Running | Stage::Verifying | Stage::Review))
                .cloned()
                .collect();
            (decisions, intents, moving)
        });
        let now = now_ms();

        if decisions.is_empty() && intents.is_empty() && moving.is_empty() {
            return empty_state(
                IconName::Check,
                Some(Tone::Success),
                "Rien ne bouge, tout va bien",
                "Donne une intention (Ctrl N) pour lancer du travail. Zyvro ne te sollicitera que pour les décisions qui te reviennent.",
            )
            .into_any_element();
        }

        div()
            .flex()
            .flex_col()
            .gap(u(28.))
            .when(!decisions.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(10.))
                        .child(section_title("Ce qui demande quelqu’un", Some(decisions.len())))
                        .child(
                            ui::card().overflow_hidden().children(
                                decisions.iter().enumerate().map(|(i, d)| self.decision_row(d, i == 0, now, cx)),
                            ),
                        ),
                )
            })
            .when(!intents.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(10.))
                        .child(section_title("Intentions à découper", Some(intents.len())))
                        .child(ui::card().overflow_hidden().children(intents.iter().map(|i| {
                            row()
                                .child(ui::tile(IconName::Sparkle, 24., 14., Some(Tone::Accent)))
                                .child(div().flex_1().min_w_0().truncate().text_size(u(12.)).child(i.text.clone()))
                                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(ui::ago(i.created_at, now)))
                                .child(mono(i.id.to_string()))
                        }))),
                )
            })
            .when(!moving.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(10.))
                        .child(section_title("Ce qui avance", Some(moving.len())))
                        .child(ui::card().overflow_hidden().children(moving.iter().map(|t| {
                            row()
                                .child(div().flex().flex_none().w(u(110.)).child(ui::pill(t.stage.label(), ui::stage_tone(t.stage), false)))
                                .child(mono(t.id.to_string()))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().truncate().text_size(u(12.)).child(t.title.clone()))
                                        .when_some(t.activity.clone(), |d, a| {
                                            d.child(div().truncate().text_size(u(11.)).text_color(theme::text_tertiary()).child(a))
                                        }),
                                )
                                .child(div().text_size(u(11.)).text_color(theme::text_secondary()).child(t.agent.clone().unwrap_or_default()))
                                .child(ui::gates(&t.gates, true))
                        }))),
                )
            })
            .into_any_element()
    }

    /// ZDecisionRow : une décision par ligne ; le détail s'ouvre dans Needs you.
    fn decision_row(&self, d: &Decision, highlight: bool, now: u64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, tone) = ui::decision_style(d.kind);
        let id = d.id;
        // Action principale : la réponse recommandée, sinon la première action primaire.
        let primary = d
            .choices
            .iter()
            .find(|c| c.recommended)
            .map(|c| (c.key.clone(), c.label.clone(), Some(c.key.clone())))
            .or_else(|| d.actions.first().map(|a| (a.id.clone(), a.label.clone(), a.key.clone())));
        let meta = d.body.clone().or_else(|| d.facts.first().map(|f| f.text.clone())).unwrap_or_default();
        let task = d.task;
        let review_task = task.filter(|_| matches!(d.kind, DecisionKind::Review | DecisionKind::Merge));

        row()
            .min_h(u(56.))
            .py(u(8.))
            .gap(u(12.))
            .when(highlight, |r| r.bg(Tone::Attention.subtle()))
            .child(ui::tile(icon, 24., 14., Some(tone)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(3.))
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(d.title.clone()))
                    .child(
                        div()
                            .flex()
                            .gap(u(4.))
                            .min_w_0()
                            .text_size(u(11.))
                            .text_color(theme::text_secondary())
                            .child(div().flex_none().text_color(tone.text()).child(d.kind.label()))
                            .child(div().truncate().child(format!("· {meta}"))),
                    ),
            )
            .child(div().flex_none().text_size(u(11.)).text_color(theme::text_tertiary()).child(ui::ago(d.created_at, now)))
            .when_some(primary, |r, (answer, label, key)| {
                r.child(
                    ui::button(gpui_kit::SharedString::from(format!("row-{id}")), label, ButtonKind::Primary, key.as_deref(), true)
                        .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, task, w, cx))),
                )
            })
            .child(
                ui::button(gpui_kit::SharedString::from(format!("row-{id}-details")), "Détails", ButtonKind::Ghost, None, true)
                    .on_click(cx.listener(move |this, _, w, cx| match review_task {
                        Some(task) => this.go_review(task, w, cx),
                        None => this.run(Action::Navigate(Destination::NeedsYou), w, cx),
                    })),
            )
    }
}

fn row() -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(u(10.))
        .px(u(12.))
        .min_h(u(40.))
        .border_b_1()
        .border_color(theme::border_subtle())
}
