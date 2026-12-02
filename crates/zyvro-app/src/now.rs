//! « Maintenant » : tout le projet en un coup d'œil. Les pistes des agents
//! sur la dernière heure (qui a travaillé sur quoi, en parallèle), ce que
//! chacun fait en ce moment, la file des tâches, la consommation, et ce que
//! le projet a accumulé sur la durée.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, div, relative};
use zyvro_core::cost::{Provider, RunRole};
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::ProjectState;
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind};

use crate::progress::clock;
use crate::screens::{mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

/// La fenêtre de la frise.
pub(crate) const WINDOW_MS: u64 = 60 * 60_000;

/// Un passage d'agent sur la frise, en fractions de la fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) label: String,
    pub(crate) tone: Tone,
    pub(crate) live: bool,
}

/// Une piste : un agent à la fois.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Track {
    pub(crate) label: String,
    pub(crate) blocks: Vec<Block>,
}

/// Un intervalle de travail, avant d'être placé sur une piste.
struct Span {
    start: u64,
    end: u64,
    label: String,
    tone: Tone,
    live: bool,
}

/// Range des intervalles sur le moins de pistes possible (aucun chevauchement
/// sur une piste) : autant de pistes que d'agents en parallèle au plus fort.
fn pack(mut spans: Vec<Span>, name: &str, start: u64, now: u64) -> Vec<Track> {
    spans.sort_by_key(|s| s.start);
    let mut tracks: Vec<(u64, Vec<Block>)> = Vec::new();
    let span_ms = now.saturating_sub(start).max(1) as f32;
    let frac = |t: u64| (t.clamp(start, now) - start) as f32 / span_ms;
    for s in spans {
        let block = Block { from: frac(s.start), to: frac(s.end).max(frac(s.start) + 0.004), label: s.label, tone: s.tone, live: s.live };
        match tracks.iter_mut().find(|(end, _)| *end <= s.start) {
            Some((end, blocks)) => {
                *end = s.end;
                blocks.push(block);
            }
            None => tracks.push((s.end, vec![block])),
        }
    }
    let n = tracks.len();
    tracks
        .into_iter()
        .enumerate()
        .map(|(i, (_, blocks))| Track { label: if n > 1 { format!("{name} {}", i + 1) } else { name.to_owned() }, blocks })
        .collect()
}

/// Les pistes de la dernière heure : manager, sessions, relecteurs, vérifications.
pub(crate) fn tracks(s: &ProjectState, agents: &[AgentInfo], now: u64) -> Vec<Track> {
    let start = now.saturating_sub(WINDOW_MS);
    let target = |r: &zyvro_core::cost::Run| r.task.clone().or_else(|| r.intent.clone()).unwrap_or_default();
    let mut by_kind: [Vec<Span>; 4] = Default::default();
    for r in s.costs.recent.iter().filter(|r| r.ended_at > start) {
        let (i, tone) = match r.role {
            RunRole::Manager => (0, Tone::Accent),
            RunRole::Session => (1, Tone::Running),
            RunRole::Reviewer => (2, Tone::Review),
        };
        by_kind[i].push(Span { start: r.started_at, end: r.ended_at, label: target(r), tone, live: false });
    }
    for a in agents {
        let (i, tone) = match a.kind {
            AgentKind::Manager => (0, Tone::Accent),
            AgentKind::Session => (1, Tone::Running),
            AgentKind::Reviewer => (2, Tone::Review),
        };
        by_kind[i].push(Span { start: a.started_at, end: now, label: a.target.clone(), tone, live: true });
    }
    for (task, runs) in &s.check_runs {
        for run in runs.iter().filter(|r| r.at > start && !r.dirty) {
            let ms: u64 = run.results.iter().map(|x| x.duration_ms).sum();
            let tone = if run.passed() { Tone::Success } else { Tone::Danger };
            by_kind[3].push(Span { start: run.at.saturating_sub(ms), end: run.at, label: task.to_string(), tone, live: false });
        }
    }
    let [manager, sessions, reviewers, checks] = by_kind;
    let mut out = Vec::new();
    out.extend(pack(manager, "Manager · Codex", start, now));
    out.extend(pack(sessions, "Session · Claude", start, now));
    out.extend(pack(reviewers, "Relecture · Codex", start, now));
    out.extend(pack(checks, "Vérifs · Zyvro", start, now));
    out
}

/// Une tâche de la file, et ce qui la retient.
struct Queued {
    task: TaskId,
    intent: IntentId,
    title: String,
    why: String,
}

fn queue(s: &ProjectState, blocker: Option<&str>) -> (Vec<Queued>, usize) {
    let mut out = Vec::new();
    for t in s.tasks.values().filter(|t| t.stage == Stage::Ready && t.agent.is_none()) {
        if s.intents.get(&t.intent).is_some_and(|i| i.status == IntentStatus::Dropped) {
            continue;
        }
        let deps: Vec<String> = t.depends_on.iter().filter(|d| !s.task_done(**d)).map(ToString::to_string).collect();
        let why = if !deps.is_empty() {
            format!("après {}", deps.join(", "))
        } else if let Some((other, path)) = s.overlap_blocker(t).filter(|_| !s.in_flight(t)) {
            format!("après {other} (même zone : {path})")
        } else if let Some(b) = blocker {
            format!("en pause : {b}")
        } else {
            "part dès qu’une session est libre".to_owned()
        };
        out.push(Queued { task: t.id, intent: t.intent, title: t.title.clone(), why });
    }
    let proposed = s.intents.values().filter(|i| i.status == IntentStatus::Proposed).count();
    (out, proposed)
}

impl Workspace {
    /// La frise, les agents en direct, la file, la consommation et la durée.
    pub(crate) fn render_now(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = now_ms();
        let agents = self.agents.agents();
        let blocker = self.agents.start_blocker().map(|b| b.short);
        let (tracks, live, (queued, proposed), limits, today, week, long) = self.engine.read(|s| {
            let live: Vec<(AgentInfo, Option<IntentId>, String)> = agents
                .iter()
                .map(|a| {
                    let (intent, about) = match a.kind {
                        AgentKind::Manager => {
                            let id = a.target.parse::<IntentId>().ok();
                            (id, id.and_then(|i| s.intents.get(&i)).map_or_else(String::new, |i| i.title()))
                        }
                        _ => {
                            let task = a.target.parse::<TaskId>().ok().and_then(|t| s.tasks.get(&t));
                            (task.map(|t| t.intent), task.and_then(|t| s.intents.get(&t.intent)).map_or_else(String::new, |i| i.title()))
                        }
                    };
                    (a.clone(), intent, about)
                })
                .collect();
            let limits: Vec<_> = s.costs.limits.values().filter(|l| l.current(now)).cloned().collect();
            let done = s.intents.values().filter(|i| i.status == IntentStatus::Done).count() + s.chapters.len();
            let knowledge = s.knowledge.iter().filter(|k| k.is_active()).count();
            let map = s.project_map.as_ref().map(|m| (m.version, m.text.chars().count() * 100 / zyvro_core::knowledge::MAP_MAX_CHARS));
            (
                tracks(s, &agents, now),
                live,
                queue(s, blocker.as_deref()),
                limits,
                s.costs.since(now, 1),
                s.costs.since(now, 7),
                (done, knowledge, map, s.costs.total),
            )
        });

        let mut sections = Vec::new();

        // Au travail : la frise et les agents en direct.
        let axis = div()
            .flex()
            .pl(u(132.))
            .text_size(u(10.5))
            .text_color(theme::text_tertiary())
            .children(["-60 min", "-45", "-30", "-15"].map(|t| div().flex_1().child(t)))
            .child(div().flex_none().child("maintenant"));
        let frise = ui::card()
            .flex()
            .flex_col()
            .gap(u(6.))
            .px(u(14.))
            .py(u(12.))
            .child(axis)
            .when(tracks.is_empty(), |c| {
                c.child(div().py(u(6.)).text_size(u(12.)).text_color(theme::text_tertiary()).child("Aucun agent n’a travaillé dans la dernière heure."))
            })
            .children(tracks.iter().map(track_row));
        let cards: Vec<AnyElement> = live.into_iter().map(|(a, intent, about)| live_card(a, intent, about, now, cx)).collect();
        let n = cards.len();
        sections.push(
            div()
                .flex()
                .flex_col()
                .gap(u(10.))
                .child(section_title("Au travail", (n > 0).then_some(n)))
                .child(frise)
                .when(n > 0, |c| c.child(div().flex().flex_wrap().gap(u(10.)).children(cards)))
                .into_any_element(),
        );

        // La file.
        if !queued.is_empty() || proposed > 0 {
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(10.))
                    .child(section_title("File d’attente", Some(queued.len())))
                    .child(
                        ui::card()
                            .overflow_hidden()
                            .children(queued.into_iter().map(|q| queue_row(q, cx)))
                            .when(proposed > 0, |c| {
                                c.child(
                                    div()
                                        .px(u(14.))
                                        .py(u(8.))
                                        .text_size(u(12.))
                                        .text_color(theme::text_secondary())
                                        .child(format!("{proposed} plan{s} proposé{s} attend{} que tu le lances", if proposed > 1 { "ent" } else { "" }, s = if proposed > 1 { "s" } else { "" })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        // Consommation, en bref.
        let limit_cells: Vec<AnyElement> = limits
            .iter()
            .map(|l| {
                let tone = match zyvro_core::model::Level::of(l.percent) {
                    zyvro_core::model::Level::Calm => None,
                    zyvro_core::model::Level::Warn => Some(Tone::Drift),
                    zyvro_core::model::Level::Critical => Some(Tone::Danger),
                };
                let reset = l.resets_at.map(|r| format!("réinitialisée dans {}", zyvro_core::text::format_duration(r.saturating_sub(now))));
                div()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .min_w(u(220.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(8.))
                            .child(div().text_size(u(12.)).child(format!("{} · {}", l.provider.label(), l.window_label())))
                            .child(div().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).text_color(tone.map_or(theme::text_primary(), Tone::text)).child(format!("{} %", l.percent))),
                    )
                    .child(ui::meter(l.percent, tone, 200., 0.8))
                    .when_some(reset, |c, r| c.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(r)))
                    .into_any_element()
            })
            .collect();
        let tokens = |t: &zyvro_core::cost::Totals, p: Provider| {
            zyvro_core::cost::format_tokens(match p {
                Provider::Claude => t.claude_tokens,
                Provider::Codex => t.codex_tokens,
            })
        };
        sections.push(
            div()
                .flex()
                .flex_col()
                .gap(u(10.))
                .child(section_title("Consommation", None))
                .child(
                    ui::card()
                        .flex()
                        .flex_wrap()
                        .gap(u(28.))
                        .px(u(16.))
                        .py(u(14.))
                        .children(limit_cells)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(u(4.))
                                .text_size(u(12.))
                                .text_color(theme::text_secondary())
                                .child(format!("Aujourd’hui : Claude {} · Codex {} jetons", tokens(&today, Provider::Claude), tokens(&today, Provider::Codex)))
                                .child(format!("7 jours : Claude {} · Codex {} jetons", tokens(&week, Provider::Claude), tokens(&week, Provider::Codex)))
                                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child("Le détail par jour et par tâche est dans Coûts.")),
                        ),
                )
                .into_any_element(),
        );

        // Le projet sur la durée.
        let (done, knowledge, map, total) = long;
        let map_text = map.map_or_else(|| "pas encore de carte".to_owned(), |(v, fill)| format!("carte v{v}, remplie à {fill} %"));
        sections.push(
            div()
                .flex()
                .flex_col()
                .gap(u(10.))
                .child(section_title("Le projet sur la durée", None))
                .child(
                    ui::card()
                        .flex()
                        .flex_wrap()
                        .gap(u(28.))
                        .px(u(16.))
                        .py(u(12.))
                        .text_size(u(12.))
                        .text_color(theme::text_secondary())
                        .child(format!("{done} intention{} livrée{}", if done > 1 { "s" } else { "" }, if done > 1 { "s" } else { "" }))
                        .child(format!("{knowledge} entrée{} de savoir", if knowledge > 1 { "s" } else { "" }))
                        .child(map_text)
                        .child(format!("{} lancements d’agents, {} jetons en tout", total.runs, zyvro_core::cost::format_tokens(total.tokens.billable()))),
                )
                .into_any_element(),
        );
        sections
    }
}

fn track_row(t: &Track) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .child(div().w(u(120.)).flex_none().truncate().text_size(u(11.)).text_color(theme::text_secondary()).child(t.label.clone()))
        .child(
            div()
                .relative()
                .flex_1()
                .h(u(20.))
                .rounded(u(4.))
                .bg(theme::bg_app())
                .children(t.blocks.iter().map(|b| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(b.from))
                        .w(relative((b.to - b.from).max(0.004)))
                        .rounded(u(3.))
                        .bg(if b.live { b.tone.solid() } else { b.tone.subtle() })
                        .border_1()
                        .border_color(b.tone.solid())
                        .overflow_hidden()
                        .px(u(4.))
                        .flex()
                        .items_center()
                        .text_size(u(10.))
                        .text_color(if b.live { theme::bg_app() } else { b.tone.text() })
                        .child(b.label.clone())
                })),
        )
        .into_any_element()
}

fn live_card(a: AgentInfo, intent: Option<IntentId>, about: String, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let (who, tone) = match a.kind {
        AgentKind::Manager => ("Manager · Codex", Tone::Accent),
        AgentKind::Session => ("Session · Claude", Tone::Running),
        AgentKind::Reviewer => ("Relecture · Codex", Tone::Review),
    };
    let steps: Vec<_> = a.steps.iter().rev().take(2).cloned().collect();
    let task = a.target.parse::<TaskId>().ok();
    div()
        .id(SharedString::from(format!("live-{}", a.name)))
        .w(u(340.))
        .flex()
        .flex_col()
        .gap(u(6.))
        .px(u(14.))
        .py(u(12.))
        .rounded(u(8.))
        .border_1()
        .border_color(tone.subtle())
        .bg(theme::bg_panel())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| {
            if let Some(intent) = intent {
                this.select_intent(intent, w, cx);
                if let Some(task) = task {
                    this.go_review(task, w, cx);
                }
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::dot(Some(tone), true))
                .child(div().text_size(u(11.5)).text_color(tone.text()).child(who))
                .child(div().flex_1())
                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("{} · {} jetons", clock(now.saturating_sub(a.started_at)), zyvro_core::cost::format_tokens(a.tokens)))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(mono(a.target.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(u(12.5)).child(a.title.clone())),
        )
        .when(!about.is_empty() && a.kind != AgentKind::Manager, |c| c.child(div().truncate().text_size(u(11.)).text_color(theme::text_tertiary()).child(about)))
        .children(steps.into_iter().enumerate().map(|(i, s)| {
            div()
                .flex()
                .gap(u(8.))
                .text_size(u(11.5))
                .child(div().w(u(40.)).flex_none().text_color(theme::text_tertiary()).child(clock(now.saturating_sub(s.at))))
                .child(div().flex_1().min_w_0().truncate().text_color(if i == 0 { theme::text_primary() } else { theme::text_secondary() }).child(s.text))
        }))
        .into_any_element()
}

fn queue_row(q: Queued, cx: &mut Context<Workspace>) -> AnyElement {
    let (intent, task) = (q.intent, q.task);
    div()
        .id(SharedString::from(format!("queued-{task}")))
        .flex()
        .items_center()
        .gap(u(10.))
        .px(u(14.))
        .py(u(8.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
        .child(ui::dot(None, true))
        .child(mono(task.to_string()))
        .child(div().flex_1().min_w_0().truncate().text_size(u(12.5)).child(q.title))
        .child(div().flex_none().text_size(u(11.)).text_color(theme::text_tertiary()).child(q.why))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u64, end: u64, label: &str) -> Span {
        Span { start, end, label: label.into(), tone: Tone::Running, live: false }
    }

    #[test]
    fn parallel_sessions_get_their_own_track() {
        // Deux sessions en même temps, puis une troisième après la première.
        let tracks = pack(vec![span(0, 50, "T-1"), span(10, 90, "T-2"), span(60, 100, "T-3")], "Session", 0, 100);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].label, "Session 1");
        assert_eq!(tracks[0].blocks.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["T-1", "T-3"]);
        assert_eq!(tracks[1].blocks[0].label, "T-2");
        assert!((tracks[0].blocks[1].from - 0.6).abs() < 1e-6);
        // Une seule piste garde le nom sans numéro.
        assert_eq!(pack(vec![span(0, 10, "T-1")], "Session", 0, 100)[0].label, "Session");
    }
}
