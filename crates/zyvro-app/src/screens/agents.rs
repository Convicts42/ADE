//! Agents : ceux qui travaillent en ce moment, puis le journal du manager. Il
//! agit par les mêmes outils que l'interface ; ce qu'il fait est daté et
//! nommé par l'outil utilisé.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, relative};
use zyvro_core::state::JournalEntry;
use zyvro_core::work::Lane;
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind};

use super::{empty_state, mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn render_agents(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        let running = self.agents.agents();
        let paused = self.agents.paused();
        let entries: Vec<JournalEntry> = self.engine.read(|s| s.journal.iter().rev().cloned().collect());
        if entries.is_empty() && running.is_empty() {
            return empty_state(
                IconName::Agents,
                None,
                if paused { "Les agents sont suspendus" } else { "Aucun agent n’a encore agi" },
                "Donne une intention (Ctrl N) : le manager la découpera, puis des sessions Claude Code travailleront en parallèle, chacune dans son worktree.",
            )
            .into_any_element();
        }
        let now = now_ms();
        div()
            .flex()
            .flex_col()
            .gap(u(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(10.))
                    .child(section_title("Au travail", Some(running.len())))
                    .when(paused, |d| {
                        d.child(
                            div()
                                .text_size(u(12.))
                                .text_color(Tone::Drift.text())
                                .child("Lancements suspendus : reprends-les depuis la palette (Ctrl K)."),
                        )
                    })
                    .when(running.is_empty() && !paused, |d| {
                        d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child("Personne ne travaille : rien n’attend d’agent."))
                    })
                    .when(!running.is_empty(), |d| {
                        d.child(ui::card().overflow_hidden().children(running.iter().map(|a| agent_row(a, now))))
                    }),
            )
            .when(!entries.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(10.))
                        .child(section_title("Journal du manager", Some(entries.len())))
                        .children(entries.into_iter().map(|e| journal_entry(e, now))),
                )
            })
            .into_any_element()
    }
}

fn agent_row(a: &AgentInfo, now: u64) -> impl IntoElement {
    let (mark, tone, what) = match a.kind {
        AgentKind::Manager => (IconName::Hub, Tone::Success, "Manager · Codex"),
        AgentKind::Session => (IconName::Prompt, Tone::Running, "Session · Claude Code"),
        AgentKind::Reviewer => (IconName::Eye, Tone::Review, "Relecteur · Codex"),
    };
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .px(u(12.))
        .min_h(u(52.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(div().flex().flex_none().w(u(110.)).child(ui::pill("En cours", Some(Tone::Running), false)))
        .child(ui::tile(mark, 24., 14., Some(tone)))
        .child(
            div()
                .flex()
                .flex_col()
                .w(u(180.))
                .flex_none()
                .child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(a.name.clone()))
                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(what)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(u(6.))
                .child(mono(a.target.clone()))
                .child(div().truncate().text_size(u(12.)).child(a.title.clone())),
        )
        .child(div().flex_none().text_size(u(11.)).text_color(theme::text_secondary()).child(Lane::Subscription.format(a.tokens)))
        .child(div().flex_none().w(u(90.)).text_size(u(11.)).text_color(theme::text_tertiary()).child(ui::ago(a.started_at, now)))
}

fn journal_entry(e: JournalEntry, now: u64) -> impl IntoElement {
    let (mark, tone) = match e.actor {
        Actor::Manager => (IconName::Hub, Tone::Success),
        Actor::Human => (IconName::User, Tone::Accent),
        _ => (IconName::Prompt, Tone::Attention),
    };
    ui::card()
        .flex()
        .flex_col()
        .gap(u(6.))
        .px(u(12.))
        .pt(u(10.))
        .pb(u(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .h(u(18.))
                .text_size(u(11.))
                .text_color(theme::text_tertiary())
                .child(ui::tile(mark, 16., 10., Some(tone)))
                .child(e.actor.label())
                .child(ui::ago(e.at, now))
                .when_some(e.tool, |d, tool| d.child(mono(tool))),
        )
        .child(div().pl(u(24.)).text_size(u(12.)).line_height(relative(1.5)).child(e.text))
}
