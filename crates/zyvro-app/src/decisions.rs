//! Les décisions, dans le fil de leur intention ou dans l'Atelier : chacune
//! sous la même forme — pourquoi, quoi, quel risque, puis des réponses en un
//! clic. Les touches affichées répondent à la première décision du fil.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, relative};
use zyvro_core::decision::{Decision, DecisionKind};

use crate::screens::mono;
use crate::theme::{self, FONT_MONO, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn decision_card(&self, d: &Decision, task_title: Option<String>, focused: bool, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let (icon, tone) = ui::decision_style(d.kind);
        let id = d.id;
        let fact_count = d.facts.len().max(1);

        let header = div()
            .flex()
            .items_center()
            .gap(u(8.))
            .min_w_0()
            .child(ui::tile(icon, 24., 14., Some(tone)))
            .child(
                div()
                    .flex_none()
                    .text_size(u(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone.text())
                    .child(d.kind.label().to_uppercase()),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap(u(6.))
                    .overflow_hidden()
                    .child(ui::tag(d.requested_by.label()))
                    .when_some(d.task, |row, task| {
                        row.child(
                            ui::tag(task_title.clone().unwrap_or_default())
                                .child(mono(task.to_string()).text_size(u(10.5))),
                        )
                    }),
            )
            .child(div().flex_none().text_size(u(11.)).text_color(theme::text_tertiary()).child(ui::ago(d.created_at, now)))
            .child(mono(id.to_string()));

        let facts = (!d.facts.is_empty()).then(|| {
            div().grid().grid_cols(fact_count as u16).gap(u(16.)).children(d.facts.iter().map(|f| {
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .min_w_0()
                    .child(ui::label(&f.label))
                    .child(div().text_size(u(12.)).text_color(theme::text_secondary()).child(f.text.clone()))
            }))
        });

        let command = d.command.as_ref().map(|c| {
            div()
                .px(u(10.))
                .py(u(8.))
                .rounded(u(6.))
                .bg(gpui_kit::rgb(0x0A0B0F))
                .border_1()
                .border_color(theme::border_subtle())
                .font_family(FONT_MONO)
                .text_size(u(12.))
                .text_color(gpui_kit::rgb(0xD5DAE3))
                .child(c.clone())
        });

        let choices = (!d.choices.is_empty()).then(|| {
            div().grid().grid_cols(d.choices.len().min(4) as u16).gap(u(8.)).children(d.choices.iter().map(|c| {
                let answer = c.key.clone();
                div()
                    .id(gpui_kit::SharedString::from(format!("{id}-{}", c.key)))
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .px(u(12.))
                    .py(u(10.))
                    .rounded(u(8.))
                    .border_1()
                    .cursor_pointer()
                    .map(|b| {
                        if c.recommended {
                            b.border_color(theme::focus_ring()).bg(theme::bg_selected())
                        } else {
                            b.border_color(theme::border_subtle()).bg(theme::bg_raised())
                        }
                    })
                    .hover(|s| s.border_color(theme::border_default()))
                    .on_click(cx.listener(move |this, _, _, cx| this.resolve(id, &answer, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .child(ui::kbd(c.key.clone()))
                            .child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(c.label.clone()))
                            .when(c.recommended, |h| h.child(div().ml_auto().child(ui::pill("Recommandé", Some(Tone::Accent), true)))),
                    )
                    .when(!c.text.is_empty(), |b| {
                        b.child(div().text_size(u(11.)).line_height(relative(1.45)).text_color(theme::text_secondary()).child(c.text.clone()))
                    })
            }))
        });

        let task = d.task;
        let reviewable = matches!(d.kind, DecisionKind::Review | DecisionKind::Merge);
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .pt(u(2.))
            .children(d.actions.iter().map(|a| {
                let answer = a.id.clone();
                ui::button(gpui_kit::SharedString::from(format!("{id}-{}", a.id)), a.label.clone(), ButtonKind::from(a.variant), a.key.as_deref(), false)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, task, w, cx)))
            }))
            .when_some(task.filter(|_| reviewable), |row, task| {
                row.child(
                    ui::button(gpui_kit::SharedString::from(format!("{id}-open")), "Voir le diff", ButtonKind::Ghost, Some("O"), false)
                        .on_click(cx.listener(move |this, _, w, cx| this.go_review(task, w, cx))),
                )
            });

        ui::card()
            .flex()
            .flex_col()
            .gap(u(12.))
            .pt(u(14.))
            .px(u(16.))
            .pb(u(16.))
            .when(focused, |c| c.border_color(theme::focus_ring()))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .child(div().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).child(d.title.clone()))
                    .when_some(d.body.clone(), |b, body| {
                        b.child(div().max_w(u(760.)).text_size(u(12.)).line_height(relative(1.55)).text_color(theme::text_secondary()).child(body))
                    }),
            )
            .children(facts)
            .children(command)
            .children(choices)
            .when(!d.actions.is_empty(), |c| c.child(actions))
            .into_any_element()
    }
}

/// Une décision tranchée, en une ligne : la question et sa réponse.
pub(crate) fn resolved_line(d: &Decision, now: u64) -> AnyElement {
    let Some(r) = &d.resolution else { return div().into_any_element() };
    let by = match r.by {
        zyvro_core::Actor::Human => "toi".to_owned(),
        zyvro_core::Actor::System => "Zyvro".to_owned(),
        ref other => other.label().to_owned(),
    };
    let (icon, tone) = ui::decision_style(d.kind);
    let expired = r.answer == zyvro_core::tools::EXPIRED;
    let answer = if expired { "sans objet".to_owned() } else { format!("→ {}", r.label) };
    div()
        .flex()
        .items_start()
        .gap(u(8.))
        .py(u(2.))
        .text_size(u(12.))
        .text_color(theme::text_tertiary())
        .child(div().pt(u(1.)).child(ui::icon(icon, 14., if expired { theme::text_tertiary() } else { tone.text() })))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_x(u(6.))
                .child(div().text_color(theme::text_secondary()).child(d.title.clone()))
                .child(div().text_color(if expired { theme::text_tertiary() } else { theme::text_primary() }).child(answer))
                .child(div().child(format!("· {by}, {}", ui::ago(r.at, now))))
                .when_some(r.note.clone().filter(|_| r.by != zyvro_core::Actor::Human || !expired), |row, note| {
                    row.child(div().w_full().text_size(u(11.)).child(note))
                }),
        )
        .into_any_element()
}
