//! Tâches : le tableau, de « prête » à « approuvée ». Une carte dit en un coup
//! d'œil quoi, qui, combien il en reste et où en sont les barrières ;
//! l'exception passe avant le reste.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, relative};
use zyvro_core::IconName;
use zyvro_core::model::Level;
use zyvro_core::work::{Flag, Stage, Task};

use super::{empty_state, mono};
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

/// Une colonne du tableau : son étape et ses tâches, avec leur exception.
type Column = (Stage, Vec<(Task, Option<Flag>)>);

/// Colonnes du tableau ; les fusionnées sortent du tableau.
const COLUMNS: [Stage; 5] = [Stage::Ready, Stage::Running, Stage::Verifying, Stage::Review, Stage::Approved];

impl Workspace {
    pub(crate) fn render_tasks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (columns, merged, total) = self.engine.read(|s| {
            let columns: Vec<Column> = COLUMNS
                .iter()
                .map(|&stage| {
                    let mut tasks: Vec<(Task, Option<Flag>)> =
                        s.tasks_in(stage).map(|t| (t.clone(), s.effective_flag(t))).collect();
                    // L'exception passe avant le reste.
                    tasks.sort_by_key(|(t, f)| (f.is_none(), t.id));
                    (stage, tasks)
                })
                .collect();
            (columns, s.tasks_in(Stage::Merged).count(), s.tasks.len())
        });

        if total == 0 {
            return empty_state(
                IconName::Kanban,
                None,
                "Aucune tâche pour l’instant",
                "Donne une intention (Ctrl N) : l’agent chef la découpera en tâches, qui apparaîtront ici.",
            )
            .into_any_element();
        }

        div()
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(
                div()
                    .grid()
                    .grid_cols(COLUMNS.len() as u16)
                    .gap(u(12.))
                    .p(u(16.))
                    .rounded(u(8.))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .children(columns.into_iter().map(|(stage, tasks)| column(stage, tasks, cx))),
            )
            .when(merged > 0, |d| {
                d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child(format!(
                    "{merged} tâche{} fusionnée{} hors du tableau.",
                    if merged > 1 { "s" } else { "" },
                    if merged > 1 { "s" } else { "" }
                )))
            })
            .into_any_element()
    }
}

fn column(stage: Stage, tasks: Vec<(Task, Option<Flag>)>, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .h(u(22.))
                .child(ui::dot(ui::stage_tone(stage), false))
                .child(ui::label(stage.column()).text_color(theme::text_secondary()))
                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(tasks.len().to_string())),
        )
        .children(tasks.into_iter().map(|(task, flag)| {
            // Une carte s'ouvre sur sa revue : ce qui a été fait, le diff, la décision.
            let id = task.id;
            div()
                .id(("task-card", id.0 as usize))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, w, cx| this.open_review(id, false, w, cx)))
                .child(task_card(task, flag))
        }))
}

fn task_card(task: Task, flag: Option<Flag>) -> impl IntoElement {
    let pct = task.budget_percent();
    let meter_tone = match pct {
        101.. => Some(Tone::Danger),
        p => match Level::of(p.min(100) as u8) {
            Level::Calm => None,
            Level::Warn => Some(Tone::Drift),
            Level::Critical => Some(Tone::Danger),
        },
    };
    let border = match flag {
        Some(Flag::Waiting | Flag::Blocked) => Tone::Attention.solid(),
        Some(Flag::Failed) => Tone::Danger.solid(),
        Some(Flag::Interrupted) => Tone::Drift.solid(),
        None => theme::border_subtle(),
    };

    ui::card()
        .border_color(border)
        .flex()
        .flex_col()
        .gap(u(8.))
        .pt(u(10.))
        .px(u(12.))
        .pb(u(12.))
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .h(u(18.))
                .min_w_0()
                .child(mono(task.id.to_string()))
                .when_some(flag, |d, f| d.child(ui::pill(f.label(), Some(ui::flag_tone(f)), true)))
                .child(div().ml_auto().child(ui::tag(task.lane.label()).h(u(18.)).px(u(5.)).text_size(u(10.5)))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(2.))
                .child(div().text_size(u(13.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.35)).child(task.title.clone()))
                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(task.role.label())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(5.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(u(11.))
                        .child(div().text_color(theme::text_secondary()).child("Budget"))
                        .child(
                            div()
                                .text_color(meter_tone.map_or(theme::text_secondary(), Tone::text))
                                .when(meter_tone.is_some(), |d| d.font_weight(FontWeight::SEMIBOLD))
                                .child(task.budget_label()),
                        ),
                )
                .child(ui::meter(pct.min(100) as u8, meter_tone, 0., 0.8).w_full()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .pt(u(8.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(u(11.))
                        .text_color(theme::text_secondary())
                        .child(task.agent.clone().unwrap_or_else(|| "pas encore d’agent".to_owned())),
                )
                .child(ui::gates(&task.gates, true)),
        )
        .when_some(task.activity.clone(), |c, activity| {
            c.child(div().text_size(u(11.)).text_color(Tone::Running.text()).child(activity))
        })
}
