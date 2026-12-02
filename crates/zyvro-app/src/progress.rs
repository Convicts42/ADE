//! L'avancement d'une intention, à côté de son fil et toujours visible : le
//! parcours de chaque tâche (session, vérifications, relecture, fusion) avec
//! ses durées, ce que fait l'agent en ce moment, et les jetons au regard du
//! budget. Le fil garde la conversation ; l'avancement vit ici.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, div, relative};
use zyvro_core::cost::RunRole;
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{Flag, GateKind, GateState, Lane, Stage, Task};
use zyvro_core::ProjectState;
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind};

use crate::screens::mono;
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

/// Une durée courte, à la seconde : « 42 s », « 3 min 39 », « 1 h 05 ».
pub(crate) fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02}"),
        (h, m, _) => format!("{h} h {m:02}"),
    }
}

use clock as format_duration;

/// Une étape du parcours d'une tâche.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub(crate) text: String,
    pub(crate) tone: Option<Tone>,
}

impl Segment {
    fn new(text: impl Into<String>, tone: Option<Tone>) -> Self {
        Self { text: text.into(), tone }
    }

    fn later() -> Self {
        Self::new("—", None)
    }
}

/// Une tâche telle que l'avancement la montre.
pub(crate) struct Lane4 {
    pub(crate) task: Task,
    /// Session, vérifications, relecture, fusion.
    pub(crate) segments: [Segment; 4],
    /// Ce qui la retient, quand elle n'a pas commencé.
    pub(crate) note: Option<String>,
}

/// Les durées des lancements d'une tâche, par rôle (ceux qui restent dans le
/// registre récent des coûts).
fn run_time(s: &ProjectState, task: TaskId, role: RunRole) -> (u64, usize) {
    s.costs
        .recent
        .iter()
        .filter(|r| r.role == role && r.task_id() == Some(task))
        .fold((0, 0), |(ms, n), r| (ms + r.ended_at.saturating_sub(r.started_at), n + 1))
}

/// Le parcours d'une tâche ; `agent` : l'agent qui y travaille en ce moment.
pub(crate) fn lane(s: &ProjectState, task: &Task, agent: Option<&AgentInfo>, now: u64) -> Lane4 {
    let flag = s.effective_flag(task);
    let gates = &task.gates;
    let elapsed = |a: &AgentInfo| format_duration(now.saturating_sub(a.started_at));

    // Session.
    let (session_ms, _) = run_time(s, task.id, RunRole::Session);
    let session = match (task.stage, agent) {
        (Stage::Running, Some(a)) if a.kind == AgentKind::Session => Segment::new(format!("● {}", elapsed(a)), Some(Tone::Running)),
        (Stage::Running, _) => Segment::new("en cours", Some(Tone::Running)),
        (Stage::Draft, _) => Segment::new("proposée", None),
        (Stage::Ready, _) if task.spent > 0 => Segment::new("reprendra", Some(Tone::Attention)),
        (Stage::Ready, _) => Segment::later(),
        _ if session_ms > 0 => Segment::new(format_duration(session_ms), Some(Tone::Success)),
        _ => Segment::new("faite", Some(Tone::Success)),
    };
    let session = match flag {
        Some(Flag::Failed) if task.stage <= Stage::Running => Segment::new("échec", Some(Tone::Danger)),
        Some(Flag::Waiting) if task.stage <= Stage::Running => Segment::new("t’attend", Some(Tone::Attention)),
        Some(Flag::Interrupted) if task.stage <= Stage::Running => Segment::new("budget atteint", Some(Tone::Attention)),
        _ => session,
    };

    // Vérifications du projet.
    let checks = s.checks.clone().unwrap_or_default();
    let owned: Vec<GateState> = [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().filter(|g| checks.owns(*g)).map(|g| gates.get(g)).collect();
    let last_run = s.check_runs.get(&task.id).and_then(|v| v.last());
    let checks_seg = if owned.is_empty() {
        if task.stage >= Stage::Verifying { Segment::new("aucune", None) } else { Segment::later() }
    } else if owned.contains(&GateState::Running) {
        Segment::new("● en cours", Some(Tone::Running))
    } else if owned.contains(&GateState::Failed) {
        Segment::new("échec", Some(Tone::Danger))
    } else if owned.iter().all(|g| *g == GateState::Passed) {
        let ms: u64 = last_run.map_or(0, |r| r.results.iter().map(|x| x.duration_ms).sum());
        Segment::new(if ms > 0 { format_duration(ms) } else { "ok".to_owned() }, Some(Tone::Success))
    } else {
        Segment::later()
    };

    // Relecture croisée.
    let (review_ms, rounds) = run_time(s, task.id, RunRole::Reviewer);
    let rounds_text = if rounds > 1 { format!(" · {rounds} tours") } else { String::new() };
    let review = match gates.get(GateKind::Review) {
        GateState::Running => match agent.filter(|a| a.kind == AgentKind::Reviewer) {
            Some(a) => Segment::new(format!("● {}", elapsed(a)), Some(Tone::Review)),
            None => Segment::new("● Codex", Some(Tone::Review)),
        },
        GateState::Passed if review_ms > 0 => Segment::new(format!("{}{rounds_text}", format_duration(review_ms)), Some(Tone::Success)),
        GateState::Passed => Segment::new("ok", Some(Tone::Success)),
        GateState::Failed => Segment::new("changements", Some(Tone::Drift)),
        GateState::Waiting => Segment::new("t’attend", Some(Tone::Attention)),
        GateState::Pending => Segment::later(),
    };

    // Fusion (et approbation, quand elle t'attend).
    let merge = match (gates.get(GateKind::Approval), gates.get(GateKind::Merge)) {
        (_, GateState::Passed) => Segment::new("fusionnée", Some(Tone::Success)),
        (_, GateState::Running) => Segment::new("● en cours", Some(Tone::Running)),
        (_, GateState::Failed) => Segment::new("échec", Some(Tone::Danger)),
        (GateState::Waiting, _) | (_, GateState::Waiting) => Segment::new("t’attend", Some(Tone::Attention)),
        _ => Segment::later(),
    };
    let merge = if task.stage == Stage::Merged { Segment::new("fusionnée", Some(Tone::Success)) } else { merge };

    let note = match task.stage {
        Stage::Draft => Some("Proposée : elle partira quand tu lanceras le plan.".to_owned()),
        Stage::Ready if agent.is_none() => {
            let deps: Vec<String> = task.depends_on.iter().filter(|d| !s.task_done(**d)).map(ToString::to_string).collect();
            if !deps.is_empty() {
                Some(format!("Part après {} : elle en dépend.", deps.join(", ")))
            } else if let Some((other, path)) = s.overlap_blocker(task).filter(|_| !s.in_flight(task)) {
                Some(format!("Part après {other} : elle modifie aussi {path}."))
            } else {
                Some("Prête : elle part dès qu’une session est libre.".to_owned())
            }
        }
        _ => None,
    };
    Lane4 { task: task.clone(), segments: [session, checks_seg, review, merge], note }
}

/// Étapes en direct montrées sous une tâche.
const LIVE_STEPS: usize = 3;

impl Workspace {
    /// Le panneau d'avancement d'une intention.
    pub(crate) fn render_progress(&mut self, id: IntentId, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let agents = self.agents.agents();
        let data = self.read(|s| {
            let intent = s.intents.get(&id)?;
            let lanes: Vec<Lane4> = intent
                .tasks
                .iter()
                .filter_map(|t| s.tasks.get(t))
                .map(|t| {
                    let agent = agents.iter().find(|a| a.kind != AgentKind::Manager && a.target == t.id.to_string());
                    lane(s, t, agent, now)
                })
                .collect();
            let archived = intent.tasks.len() - lanes.len();
            let mut totals = s.costs.intents.get(&id).copied().unwrap_or_default();
            if let Some(c) = s.chapters.get(&id) {
                totals.merge(&c.totals);
            }
            let started = lanes.iter().filter(|l| l.task.stage > Stage::Draft).map(|l| l.task.created_at).min();
            let finished = intent.finished_at;
            Some((lanes, archived, totals.tokens.billable(), started, finished, intent.status))
        });
        let Some((lanes, archived, tokens, started, finished, status)) = data else { return div().into_any_element() };

        let total = lanes.len() + archived;
        let merged = archived + lanes.iter().filter(|l| l.task.stage == Stage::Merged).count();
        let budget: u64 = lanes.iter().filter(|l| l.task.lane == Lane::Subscription).map(|l| l.task.budget).sum();
        let since = started.map(|at| {
            let end = finished.filter(|_| status.is_closed()).unwrap_or(now);
            format!("{} {}", if status.is_closed() { "en" } else { "depuis" }, format_duration(end.saturating_sub(at)))
        });
        let open = self.review.as_ref().map(|r| r.task);

        let bar = div().flex().gap(u(3.)).children(lanes.iter().map(|l| {
            let tone = l.segments.iter().rev().find_map(|s| s.tone).filter(|_| l.task.stage > Stage::Draft);
            let tone = if l.task.stage == Stage::Merged { Some(Tone::Success) } else { tone };
            div().flex_1().h(u(6.)).rounded(u(3.)).bg(tone.map_or(theme::border_subtle(), Tone::solid))
        }));

        let header = div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .px(u(18.))
            .py(u(14.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child("Avancement"))
                    .when_some(since, |c, since| c.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(since)))
                    .child(div().flex_1())
                    .child(div().text_size(u(12.)).child(format!("{merged} / {total} fusionnée{}", if merged > 1 { "s" } else { "" }))),
            )
            .child(bar)
            .child(
                div()
                    .flex()
                    .gap(u(14.))
                    .text_size(u(11.))
                    .text_color(theme::text_secondary())
                    .child(format!("{} jetons", zyvro_core::cost::format_tokens(tokens)))
                    .when(budget > 0, |c| c.child(format!("budget des tâches {}", zyvro_core::cost::format_tokens(budget))))
                    .when(archived > 0, |c| c.child(format!("{archived} archivée{}", if archived > 1 { "s" } else { "" }))),
            );

        let columns = div()
            .flex()
            .gap(u(4.))
            .pl(u(2.))
            .text_size(u(10.5))
            .text_color(theme::text_tertiary())
            .children(["Session", "Vérifs", "Relecture", "Fusion"].map(|t| div().flex_1().child(t)));

        let cards: Vec<AnyElement> = lanes
            .iter()
            .map(|l| {
                let agent = agents.iter().find(|a| a.kind != AgentKind::Manager && a.target == l.task.id.to_string());
                lane_card(l, agent, open == Some(l.task.id), now, cx)
            })
            .collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("progress")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(u(10.)).px(u(18.)).py(u(14.)).child(columns).children(cards)),
            )
            .into_any_element()
    }
}

fn lane_card(l: &Lane4, agent: Option<&AgentInfo>, selected: bool, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let task = &l.task;
    let id = task.id;
    let running = agent.is_some();
    let waiting = matches!(task.stage, Stage::Draft | Stage::Ready) && !running;
    let who = agent.map(|a| match a.kind {
        AgentKind::Reviewer => ("Codex relit", Tone::Review),
        _ => ("Claude", Tone::Running),
    });
    let percent = task.budget_percent().min(100) as f32 / 100.;
    let steps: Vec<_> = agent.map(|a| a.steps.iter().rev().take(LIVE_STEPS).cloned().collect()).unwrap_or_default();

    div()
        .id(SharedString::from(format!("lane-{id}")))
        .flex()
        .flex_col()
        .gap(u(8.))
        .px(u(12.))
        .py(u(10.))
        .rounded(u(8.))
        .border_1()
        .border_color(if selected {
            theme::focus_ring()
        } else if running {
            Tone::Running.subtle()
        } else {
            theme::border_subtle()
        })
        .when(!waiting, |c| c.bg(theme::bg_panel()))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(mono(id.to_string()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(u(12.5))
                        .text_color(if waiting { theme::text_secondary() } else { theme::text_primary() })
                        .child(task.title.clone()),
                )
                .when_some(who, |c, (who, tone)| c.child(ui::pill(who, Some(tone), true))),
        )
        .when(!waiting || task.stage == Stage::Ready && task.spent > 0, |c| {
            c.child(div().flex().gap(u(4.)).children(l.segments.iter().map(segment)))
        })
        .children(steps.into_iter().enumerate().map(|(i, step)| {
            div()
                .flex()
                .gap(u(8.))
                .text_size(u(11.5))
                .line_height(relative(1.4))
                .child(
                    div()
                        .w(u(44.))
                        .flex_none()
                        .text_color(if i == 0 { Tone::Running.text() } else { theme::text_tertiary() })
                        .child(format_duration(now.saturating_sub(step.at))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if i == 0 { theme::text_primary() } else { theme::text_secondary() })
                        .child(step.text),
                )
        }))
        .when_some(l.note.clone(), |c, note| c.child(div().text_size(u(11.5)).text_color(theme::text_tertiary()).child(note)))
        .when(task.stage > Stage::Draft && task.lane == Lane::Subscription, |c| {
            c.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .text_size(u(11.))
                    .text_color(theme::text_tertiary())
                    .child(
                        div()
                            .flex_1()
                            .h(u(3.))
                            .rounded(u(2.))
                            .bg(theme::border_subtle())
                            .child(div().h(u(3.)).rounded(u(2.)).w(relative(percent)).bg(if running { Tone::Running.solid() } else { theme::text_tertiary() })),
                    )
                    .child(task.budget_label()),
            )
        })
        .into_any_element()
}

fn segment(seg: &Segment) -> impl IntoElement + use<> {
    let (fg, bg, border) = match seg.tone {
        Some(t) => (t.text(), Some(t.subtle()), t.subtle()),
        None => (theme::text_tertiary(), None, theme::border_subtle()),
    };
    div()
        .flex_1()
        .min_w_0()
        .h(u(22.))
        .px(u(6.))
        .flex()
        .items_center()
        .rounded(u(4.))
        .border_1()
        .border_color(border)
        .when_some(bg, |c, bg| c.bg(bg))
        .text_size(u(10.5))
        .text_color(fg)
        .truncate()
        .child(seg.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_task_shows_its_session_and_what_comes_after() {
        let mut s = ProjectState::default();
        let task = Task {
            id: TaskId(11),
            intent: IntentId(6),
            title: "Checksums".into(),
            brief: String::new(),
            role: zyvro_core::work::Role::Implementer,
            lane: Lane::Subscription,
            budget: 300_000,
            spent: 38_000,
            depends_on: Vec::new(),
            stage: Stage::Running,
            flag: None,
            gates: Default::default(),
            agent: Some("t-11".into()),
            activity: None,
            summary: None,
            report: None,
            touches: Vec::new(),
            created_at: 0,
            updated_at: 0,
        };
        s.tasks.insert(task.id, task.clone());
        let agent = AgentInfo { kind: AgentKind::Session, name: "t-11".into(), target: "T-11".into(), title: String::new(), started_at: 1_000, tokens: 0, steps: Vec::new() };
        let l = lane(&s, &task, Some(&agent), 63_000);
        assert_eq!(l.segments[0], Segment::new("● 1 min 02", Some(Tone::Running)));
        assert_eq!(l.segments[2], Segment::later());
        assert_eq!(l.note, None);

        let mut merged = task.clone();
        merged.stage = Stage::Merged;
        let l = lane(&s, &merged, None, 63_000);
        assert_eq!(l.segments[0], Segment::new("faite", Some(Tone::Success)));
        assert_eq!(l.segments[3], Segment::new("fusionnée", Some(Tone::Success)));
    }
}
