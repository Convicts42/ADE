//! L'avancement d'une intention, à côté de son fil et toujours visible : le
//! parcours de chaque tâche (session, vérifications, relecture, fusion) avec
//! ses durées, ce que fait l'agent en ce moment, et les jetons au regard du
//! budget. Le fil garde la conversation ; l'avancement vit ici.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, SharedString, div, relative};
use zyvro_core::cost::RunRole;
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{Flag, GateKind, GateState, Lane, Stage, Task};
use zyvro_core::ProjectState;
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind};

use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui;
use crate::workspace::Workspace;

/// Gardé pour l'écran « Maintenant » : la même durée que [`ui::elapsed`].
pub(crate) use crate::ui::elapsed as clock;

/// Étapes en direct montrées pour un agent, dans l'avancement comme dans la revue.
pub(crate) const LIVE_STEPS: usize = 4;

/// Largeur de la colonne des durées d'étape : « 12 min 05 » en 11 px y tient.
/// Hors échelle : c'est la largeur du texte, pas un espacement.
const STEP_TIME_W: f32 = 56.;

/// Les dernières étapes d'un agent, la plus récente en haut : il y a combien
/// de temps, et quoi. Partagé par l'avancement et la revue.
pub(crate) fn live_steps(agent: &AgentInfo, now: u64) -> Div {
    let steps: Vec<_> = agent.steps.iter().rev().take(LIVE_STEPS).collect();
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S1))
        .text_size(u(text::XS))
        .line_height(relative(leading::NORMAL))
        .when(steps.is_empty(), |d| d.child(div().text_color(theme::text_tertiary()).child("Elle démarre…")))
        .children(steps.into_iter().enumerate().map(|(i, step)| {
            div()
                .flex()
                .gap(u(sp::S4))
                .child(
                    div()
                        .w(u(STEP_TIME_W))
                        .flex_none()
                        .font_features(theme::tabular())
                        .text_color(if i == 0 { Tone::Running.text() } else { theme::text_tertiary() })
                        .child(ui::elapsed(now.saturating_sub(step.at))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if i == 0 { theme::text_primary() } else { theme::text_secondary() })
                        .child(step.text.clone()),
                )
        }))
}

/// Qui travaille sur la tâche en ce moment : la session (Claude), la relecture
/// (Codex) ou Zyvro (vérifications, fusion). Les mêmes marques partout.
pub(crate) fn worker_mark(task: &Task, agent: Option<&AgentInfo>) -> Option<Div> {
    let checks = [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().any(|g| task.gates.get(g) == GateState::Running);
    match agent.map(|a| a.kind) {
        Some(AgentKind::Reviewer) => Some(ui::identity_mark(Identity::Gpt, "Codex · relecture")),
        Some(_) => Some(ui::identity_mark(Identity::Claude, "Claude · session")),
        None if checks => Some(ui::identity_mark(Identity::Zyvro, "Zyvro · vérifications")),
        None if task.gates.get(GateKind::Merge) == GateState::Running => Some(ui::identity_mark(Identity::Zyvro, "Zyvro · fusion")),
        None => None,
    }
}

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
    /// La teinte de la carte : en cours, en échec, qui t'attend.
    pub(crate) tone: Option<Tone>,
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
    let since = |a: &AgentInfo| ui::elapsed(now.saturating_sub(a.started_at));

    // Session.
    let (session_ms, _) = run_time(s, task.id, RunRole::Session);
    let session = match (task.stage, agent) {
        (Stage::Running, Some(a)) if a.kind == AgentKind::Session => Segment::new(since(a), Some(Tone::Running)),
        (Stage::Running, _) => Segment::new("En cours", Some(Tone::Running)),
        (Stage::Draft, _) => Segment::new("Proposée", None),
        (Stage::Ready, _) if task.spent > 0 => Segment::new("Reprendra", Some(Tone::Attention)),
        (Stage::Ready, _) => Segment::later(),
        _ if session_ms > 0 => Segment::new(ui::elapsed(session_ms), Some(Tone::Success)),
        _ => Segment::new("Faite", Some(Tone::Success)),
    };
    let session = match flag {
        Some(Flag::Failed) if task.stage <= Stage::Running => Segment::new("Échec", Some(Tone::Danger)),
        Some(Flag::Waiting) if task.stage <= Stage::Running => Segment::new("T’attend", Some(Tone::Attention)),
        Some(Flag::Interrupted) if task.stage <= Stage::Running => Segment::new("Budget atteint", Some(Tone::Drift)),
        _ => session,
    };

    // Vérifications du projet.
    let checks = s.checks.clone().unwrap_or_default();
    let owned: Vec<GateState> = [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().filter(|g| checks.owns(*g)).map(|g| gates.get(g)).collect();
    let last_run = s.check_runs.get(&task.id).and_then(|v| v.last());
    let checks_seg = if owned.is_empty() {
        if task.stage >= Stage::Verifying { Segment::new("Aucune", None) } else { Segment::later() }
    } else if owned.contains(&GateState::Running) {
        Segment::new("En cours", Some(Tone::Running))
    } else if owned.contains(&GateState::Failed) {
        Segment::new("Échec", Some(Tone::Danger))
    } else if owned.iter().all(|g| *g == GateState::Passed) {
        let ms: u64 = last_run.map_or(0, |r| r.results.iter().map(|x| x.duration_ms).sum());
        Segment::new(if ms > 0 { ui::elapsed(ms) } else { "Réussies".to_owned() }, Some(Tone::Success))
    } else {
        Segment::later()
    };

    // Relecture.
    let (review_ms, rounds) = run_time(s, task.id, RunRole::Reviewer);
    let rounds_text = if rounds > 1 { format!(" · {rounds} tours") } else { String::new() };
    let review = match gates.get(GateKind::Review) {
        GateState::Running => match agent.filter(|a| a.kind == AgentKind::Reviewer) {
            Some(a) => Segment::new(since(a), Some(Tone::Running)),
            None => Segment::new("En cours", Some(Tone::Running)),
        },
        GateState::Passed if review_ms > 0 => Segment::new(format!("{}{rounds_text}", ui::elapsed(review_ms)), Some(Tone::Success)),
        GateState::Passed => Segment::new("Approuvée", Some(Tone::Success)),
        GateState::Failed => Segment::new("Changements", Some(Tone::Drift)),
        GateState::Waiting => Segment::new("T’attend", Some(Tone::Attention)),
        GateState::Pending => Segment::later(),
    };

    // Fusion (et approbation, quand elle t'attend).
    let merge = match (gates.get(GateKind::Approval), gates.get(GateKind::Merge)) {
        (_, GateState::Passed) => Segment::new("Fusionnée", Some(Tone::Success)),
        (_, GateState::Running) => Segment::new("En cours", Some(Tone::Running)),
        (_, GateState::Failed) => Segment::new("Échec", Some(Tone::Danger)),
        (GateState::Waiting, _) | (_, GateState::Waiting) => Segment::new("T’attend", Some(Tone::Attention)),
        _ => Segment::later(),
    };
    let merge = if task.stage == Stage::Merged { Segment::new("Fusionnée", Some(Tone::Success)) } else { merge };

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
    let segments = [session, checks_seg, review, merge];
    let tone = if segments.iter().any(|s| s.tone == Some(Tone::Danger)) {
        Some(Tone::Danger)
    } else if agent.is_some() || segments.iter().any(|s| s.tone == Some(Tone::Running)) {
        Some(Tone::Running)
    } else if segments.iter().any(|s| s.tone == Some(Tone::Attention)) {
        Some(Tone::Attention)
    } else {
        None
    };
    Lane4 { task: task.clone(), segments, note, tone }
}

/// La teinte d'une tâche dans la barre d'en-tête : fusionnée, sinon l'étape
/// la plus avancée qui a un état.
fn bar_tone(l: &Lane4) -> Option<Tone> {
    match l.task.stage {
        Stage::Merged => Some(Tone::Success),
        Stage::Draft => None,
        _ => l.tone.or_else(|| l.segments.iter().rev().find_map(|s| s.tone)),
    }
}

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
        if total == 0 {
            return before_plan().into_any_element();
        }
        let merged = archived + lanes.iter().filter(|l| l.task.stage == Stage::Merged).count();
        let budget: u64 = lanes.iter().filter(|l| l.task.lane == Lane::Subscription).map(|l| l.task.budget).sum();
        let since = started.map(|at| {
            let end = finished.filter(|_| status.is_closed()).unwrap_or(now);
            format!("{} {}", if status.is_closed() { "en" } else { "depuis" }, ui::elapsed(end.saturating_sub(at)))
        });
        let open = self.review.as_ref().map(|r| r.task);

        // Une case par tâche ; les tâches archivées comptent comme fusionnées.
        let bar = div()
            .flex()
            .gap(u(sp::S1))
            .children((0..archived).map(|_| bar_cell(Some(Tone::Success))))
            .children(lanes.iter().map(|l| bar_cell(bar_tone(l))));

        let meta = [
            Some(format!("{} jetons", zyvro_core::cost::format_tokens(tokens))),
            (budget > 0).then(|| format!("budget des tâches {}", zyvro_core::cost::format_tokens(budget))),
            (archived > 0).then(|| ui::plural(archived, "archivée")),
        ];

        let header = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(sp::S4))
            .px(u(sp::S8))
            .pt(u(sp::S6))
            .pb(u(sp::S6))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(u(sp::S4))
                    .child(div().text_size(u(text::BASE)).font_weight(FontWeight::SEMIBOLD).child("Avancement"))
                    .when_some(since, |c, since| c.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(since)))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_none()
                            .text_size(u(text::SM))
                            .font_features(theme::tabular())
                            .text_color(theme::text_secondary())
                            .child(format!("{merged}/{total} {}", ui::plural_word(merged, "fusionnée"))),
                    ),
            )
            .child(bar)
            .child(
                div()
                    .text_size(u(text::XS))
                    .font_features(theme::tabular())
                    .text_color(theme::text_tertiary())
                    .child(meta.into_iter().flatten().collect::<Vec<_>>().join(" · ")),
            );

        let columns = div()
            .flex()
            .gap(u(sp::S2))
            // Calées sur les cases des cartes : leur marge plus leur bordure de 1 px.
            .px(u(sp::S6 + 1.))
            .text_size(u(text::XXS))
            .text_color(theme::text_tertiary())
            .children(["Session", "Vérifications", "Relecture", "Fusion"].map(|t| div().flex_1().min_w_0().truncate().child(t)));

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
                    .child(div().flex().flex_col().gap(u(sp::S4)).px(u(sp::S8)).py(u(sp::S6)).child(columns).children(cards)),
            )
            .into_any_element()
    }
}

/// Une case de la barre d'en-tête.
fn bar_cell(tone: Option<Tone>) -> Div {
    div().flex_1().h(u(sp::S2)).rounded_full().bg(tone.map_or(theme::border_subtle(), Tone::solid))
}

/// Avant le plan : le manager découpe encore l'intention en tâches.
fn before_plan() -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .px(u(sp::S8))
                .py(u(sp::S6))
                .border_b_1()
                .border_color(theme::border_subtle())
                .text_size(u(text::BASE))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Avancement"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S6))
                .px(u(sp::S8))
                .py(u(sp::S7))
                .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child("Pas encore de tâches : le manager prépare le plan."))
                .child(ui::skeleton_lines("progress-before-plan", 3)),
        )
}

fn lane_card(l: &Lane4, agent: Option<&AgentInfo>, selected: bool, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let task = &l.task;
    let id = task.id;
    let waiting = matches!(task.stage, Stage::Draft | Stage::Ready) && agent.is_none();
    let percent = task.budget_percent().min(100) as u8;
    let budget_tone = match task.budget_percent() {
        100.. => Some(Tone::Danger),
        80..=99 => Some(Tone::Drift),
        _ => None,
    };

    ui::card_interactive_tone(SharedString::from(format!("lane-{id}")), selected, l.tone)
        .flex()
        .flex_col()
        .gap(u(sp::S4))
        .px(u(sp::S6))
        .py(u(sp::S5))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(ui::mono(id.to_string()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(u(text::CONTROL))
                        .text_color(if waiting { theme::text_secondary() } else { theme::text_primary() })
                        .child(task.title.clone()),
                )
                .children(worker_mark(task, agent)),
        )
        .when(!waiting || task.stage == Stage::Ready && task.spent > 0, |c| {
            c.child(div().flex().gap(u(sp::S2)).children(l.segments.iter().enumerate().map(|(i, seg)| segment(id, i, seg))))
        })
        .when_some(agent, |c, a| c.child(live_steps(a, now)))
        .when_some(l.note.clone(), |c, note| c.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(note)))
        .when(task.stage > Stage::Draft && task.lane == Lane::Subscription, |c| {
            c.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .child(div().flex_1().min_w_0().child(ui::meter_sized(percent, budget_tone, None, 0., false)))
                    .child(
                        div()
                            .flex_none()
                            .text_size(u(text::XS))
                            .font_features(theme::tabular())
                            .text_color(budget_tone.map_or(theme::text_tertiary(), Tone::text))
                            .child(task.budget_label()),
                    ),
            )
        })
        .into_any_element()
}

/// Une case du parcours : la forme d'état, puis la durée ou le mot.
fn segment(task: TaskId, index: usize, seg: &Segment) -> Div {
    let (fg, bg, border) = match seg.tone {
        Some(t) => (t.text(), t.subtle(), t.border()),
        None => (theme::text_tertiary(), theme::transparent(), theme::border_subtle()),
    };
    let lead = match seg.tone {
        Some(Tone::Running) => {
            Some(ui::running_dot(ElementId::from((SharedString::from(format!("seg-{task}")), index)), true).into_any_element())
        }
        Some(t) => Some(ui::dot(Some(t), true).into_any_element()),
        None => None,
    };
    div()
        .flex_1()
        .min_w_0()
        .h(u(size::CONTROL_SM))
        .px(u(sp::S3))
        .flex()
        .items_center()
        .gap(u(sp::S2))
        .rounded(u(radius::SM))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(u(text::XXS))
        .font_features(theme::tabular())
        .text_color(fg)
        .children(lead)
        .child(div().min_w_0().truncate().child(seg.text.clone()))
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
        assert_eq!(l.segments[0], Segment::new("1 min 02", Some(Tone::Running)));
        assert_eq!(l.segments[2], Segment::later());
        assert_eq!(l.note, None);
        assert_eq!(l.tone, Some(Tone::Running));

        let mut merged = task.clone();
        merged.stage = Stage::Merged;
        let l = lane(&s, &merged, None, 63_000);
        assert_eq!(l.segments[0], Segment::new("Faite", Some(Tone::Success)));
        assert_eq!(l.segments[3], Segment::new("Fusionnée", Some(Tone::Success)));
        assert_eq!(bar_tone(&l), Some(Tone::Success));
    }
}
