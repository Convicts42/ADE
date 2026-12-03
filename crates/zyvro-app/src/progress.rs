//! L'avancement d'une intention, à côté de son fil et toujours visible :
//! combien de tâches sont fusionnées, la chaîne de chaque tâche (code,
//! vérifications, relecture, fusion), les agents « à l'établi » avec leur
//! battement d'activité, et ce qui va se passer ensuite. Le fil garde la
//! conversation ; l'avancement dit où on en est, d'un coup d'œil.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, HighlightStyle, SharedString, StyledText, div, relative};
use zyvro_core::IconName;
use zyvro_core::decision::DecisionKind;
use zyvro_core::diff::DiffStats;
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{Flag, GateKind, GateState, IntentStatus, Lane, Stage, Task};
use zyvro_core::ProjectState;
use zyvro_engine::engine::{local_offset_minutes, now_ms};
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::theme::{self, Identity, Tone, radius, sp, text, u};
use crate::ui;
use crate::workspace::Workspace;

/// Le titre du panneau (`t-title`).
const PANEL_TITLE: f32 = 15.;
/// Le grand chiffre « 1/3 » (ZKpi) : plus grand que tout le reste du panneau.
const BIG_FIGURE: f32 = 28.;
/// La colonne des identifiants (« T-12 ») dans la chaîne.
const CHAIN_ID_W: f32 = 40.;
/// Une ligne de la chaîne : le point (12 px) et un peu d'air pour le survol.
const CHAIN_ROW_H: f32 = 24.;
/// Un point de la chaîne.
const NODE: f32 = 12.;
/// La tuile de marque d'une carte d'agent.
const BRAND_TILE: f32 = 32.;
/// Le battement : barres sur les dernières minutes, tranches de 6 s.
pub(crate) const BEAT_BARS: usize = 30;
const BEAT_SLICE_MS: u64 = 6_000;
/// Hauteur du battement.
const BEAT_H: f32 = 22.;
/// Les dernières barres, plus claires : ce qui se passe maintenant.
const BEAT_RECENT: usize = 3;
/// Les graduations de la jauge de budget (une grande toutes les cinq).
const RULER_TICKS: usize = 21;
/// Étapes montrées sur une carte d'agent.
const TRAIL_STEPS: usize = 3;
/// Une ligne d'étape sur le fil pointillé.
const TRAIL_ROW_H: f32 = 28.;
/// Les tâches fusionnées montrées en lignes compactes ; les autres sont comptées.
const MERGED_ROWS: usize = 3;
/// Les prochaines étapes annoncées dans « Ensuite ».
const NEXT_STEPS: usize = 3;

// ---------------------------------------------------------------------------
// Les agents au travail (et ceux de la démonstration)
// ---------------------------------------------------------------------------

impl Workspace {
    /// Les agents qui travaillent dans le projet à l'écran. En build de
    /// développement, `ZYVRO_DEMO_AGENTS=1` y ajoute une session et une
    /// relecture factices, pour voir l'avancement vivre sans lancer d'agent.
    pub(crate) fn live_agents(&self) -> Vec<AgentInfo> {
        let mut agents = self.agents.agents();
        if cfg!(debug_assertions) && std::env::var_os("ZYVRO_DEMO_AGENTS").is_some_and(|v| v == "1") {
            let now = now_ms();
            agents.extend(self.engine.read(|s| demo_agents(s, now)));
        }
        agents
    }
}

/// Une session sur la première tâche en cours (ou reprise), une relecture sur
/// la première tâche en revue. Leurs étapes suivent l'horloge : le battement bouge.
fn demo_agents(s: &ProjectState, now: u64) -> Vec<AgentInfo> {
    static T0: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let t0 = *T0.get_or_init(|| now);
    const SAYS: [&str; 8] = [
        "Lit src/textures/cache.rs",
        "Cherche « TextureCache » dans src",
        "Lit src/textures/mod.rs",
        "Lance cargo build -p demo",
        "Modifie src/textures/mod.rs",
        "Lance cargo test -p demo_textures",
        "Écrit src/textures/tests.rs",
        "« Le chargeur passe par le cache »",
    ];
    let mut out = Vec::new();
    if let Some(t) = s.tasks.values().find(|t| t.stage == Stage::Running || (t.stage == Stage::Ready && t.spent > 0)) {
        let last = now / BEAT_SLICE_MS;
        let mut steps = Vec::new();
        for slot in last.saturating_sub(BEAT_BARS as u64)..=last {
            // Un rythme irrégulier mais stable d'un rendu à l'autre, plus dense à la fin.
            let n = match last - slot {
                0 => 2,
                1 | 2 => 3,
                _ => [0, 0, 1, 1, 2][((slot.wrapping_mul(2_654_435_761) >> 7) % 5) as usize],
            };
            for j in 0..n {
                let at = slot * BEAT_SLICE_MS + j * 1_700;
                if at <= now {
                    let text = SAYS[((slot + j) % SAYS.len() as u64) as usize].to_owned();
                    steps.push(zyvro_engine::Step { at, text });
                }
            }
        }
        if let Some(last) = steps.last_mut() {
            last.text = "Modifie src/textures/mod.rs".to_owned();
        }
        let keep = steps.len().saturating_sub(30);
        steps.drain(..keep);
        out.push(AgentInfo {
            kind: AgentKind::Session,
            provider: zyvro_core::cost::Provider::Claude,
            choice: Some("Sonnet · effort élevé".into()),
            name: "démo-session".into(),
            target: t.id.to_string(),
            title: t.title.clone(),
            started_at: t0.saturating_sub(192_000),
            tokens: 61_000,
            steps,
            last_output: t0,
        });
    }
    if let Some(t) = s.tasks.values().find(|t| t.stage == Stage::Review) {
        out.push(AgentInfo {
            kind: AgentKind::Reviewer,
            provider: zyvro_core::cost::Provider::Codex,
            choice: Some("Codex · effort élevé".into()),
            name: "démo-relecture".into(),
            target: t.id.to_string(),
            title: t.title.clone(),
            started_at: t0.saturating_sub(64_000),
            tokens: 18_000,
            steps: vec![
                zyvro_engine::Step { at: t0.saturating_sub(60_000), text: "Lance git diff zyvro/T-5".into() },
                zyvro_engine::Step { at: t0.saturating_sub(20_000), text: "Lit src/profiler/cache.rs".into() },
            ],
            last_output: t0,
        });
    }
    out
}

/// L'agent (session ou relecture) qui travaille sur cette tâche.
fn agent_on(agents: &[AgentInfo], task: TaskId) -> Option<&AgentInfo> {
    let id = task.to_string();
    agents.iter().find(|a| a.kind != AgentKind::Manager && a.target == id)
}

/// Qui travaille sur la tâche en ce moment : la session (Claude), la relecture
/// (Codex) ou Atlas Editor (vérifications, fusion). Les mêmes marques partout.
pub(crate) fn worker_mark(task: &Task, agent: Option<&AgentInfo>) -> Option<Div> {
    let checks = [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().any(|g| task.gates.get(g) == GateState::Running);
    match agent.map(|a| a.kind) {
        Some(AgentKind::Reviewer) => agent.map(|a| ui::identity_mark(Identity::of(a.provider), format!("{} · relecture", a.provider.label()))),
        Some(_) => Some(ui::identity_mark(Identity::Claude, "Claude · session")),
        None if checks => Some(ui::identity_mark(Identity::Atlas, "Atlas Editor · vérifications")),
        None if task.gates.get(GateKind::Merge) == GateState::Running => Some(ui::identity_mark(Identity::Atlas, "Atlas Editor · fusion")),
        None => None,
    }
}

// ---------------------------------------------------------------------------
// La chaîne : une tâche, quatre étapes
// ---------------------------------------------------------------------------

/// L'état d'une étape de la chaîne d'une tâche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    /// Faite : point plein vert.
    Done,
    /// En cours (cyan) ou en relecture (violet) ; `live` : un agent y
    /// travaille, l'anneau pulse.
    Now { tone: Tone, live: bool },
    /// Elle t'attend : anneau ambre.
    Waiting,
    /// Échec : carré brique.
    Failed,
    /// À venir : cercle creux.
    Pending,
}

impl Node {
    fn color(self) -> gpui_kit::Rgba {
        match self {
            Node::Done => Tone::Success.solid(),
            Node::Now { tone, .. } => tone.solid(),
            Node::Waiting => Tone::Attention.solid(),
            Node::Failed => Tone::Danger.solid(),
            Node::Pending => theme::bg_active(),
        }
    }

    /// Le mot de l'état, pour l'infobulle d'une ligne.
    fn word(self, step: usize) -> &'static str {
        match (self, step) {
            (Node::Done, 3) => "fusionnée",
            (Node::Done, _) => "faite",
            (Node::Now { .. }, 0) => "session en cours",
            (Node::Now { .. }, 1) => "vérifications en cours",
            (Node::Now { .. }, 2) => "en relecture",
            (Node::Now { .. }, _) => "fusion en cours",
            (Node::Waiting, _) => "t’attend",
            (Node::Failed, _) => "échec",
            (Node::Pending, _) => "à venir",
        }
    }
}

/// Les colonnes de la chaîne.
const STEPS: [&str; 4] = ["Code", "Vérifs", "Relecture", "Fusion"];

/// La chaîne d'une tâche : code, vérifications, relecture, fusion.
/// `agent` : l'agent qui y travaille en ce moment.
pub(crate) fn chain(s: &ProjectState, task: &Task, agent: Option<&AgentInfo>) -> [Node; 4] {
    let flag = s.effective_flag(task);
    let gates = &task.gates;
    let stage = task.stage;
    let session_live = agent.is_some_and(|a| a.kind == AgentKind::Session);
    let review_live = agent.is_some_and(|a| a.kind == AgentKind::Reviewer);
    let early = stage <= Stage::Running && !review_live;

    let code = match flag {
        _ if session_live => Node::Now { tone: Tone::Running, live: true },
        Some(Flag::Failed) if early => Node::Failed,
        Some(_) if early && stage == Stage::Running => Node::Waiting,
        _ => match stage {
            Stage::Draft | Stage::Ready if !review_live => Node::Pending,
            Stage::Running if !review_live => Node::Now { tone: Tone::Running, live: false },
            _ => Node::Done,
        },
    };

    let owned: Vec<GateState> = s.checks.as_ref().map_or_else(Vec::new, |c| c.commands().iter().map(|(g, _)| gates.get(*g)).collect());
    let checks = if owned.contains(&GateState::Running) {
        Node::Now { tone: Tone::Running, live: true }
    } else if owned.contains(&GateState::Failed) {
        Node::Failed
    } else if stage == Stage::Verifying {
        Node::Now { tone: Tone::Running, live: false }
    } else if code != Node::Done {
        Node::Pending
    } else {
        Node::Done
    };

    let review = match gates.get(GateKind::Review) {
        _ if review_live => Node::Now { tone: Tone::Review, live: true },
        GateState::Running => Node::Now { tone: Tone::Review, live: true },
        GateState::Failed if stage <= Stage::Running => Node::Failed,
        GateState::Waiting => Node::Waiting,
        GateState::Passed => Node::Done,
        _ if stage == Stage::Review => Node::Now { tone: Tone::Review, live: false },
        _ if stage >= Stage::Approved => Node::Done,
        _ => Node::Pending,
    };

    let merge = match (gates.get(GateKind::Approval), gates.get(GateKind::Merge)) {
        _ if stage == Stage::Merged => Node::Done,
        (_, GateState::Passed) => Node::Done,
        (_, GateState::Running) => Node::Now { tone: Tone::Running, live: true },
        (_, GateState::Failed) => Node::Failed,
        (GateState::Waiting, _) | (_, GateState::Waiting) => Node::Waiting,
        _ => Node::Pending,
    };
    [code, checks, review, merge]
}

// ---------------------------------------------------------------------------
// Le battement d'activité
// ---------------------------------------------------------------------------

/// Le nombre d'étapes par tranche de 6 s sur les 3 dernières minutes, la plus
/// récente à la fin. Les tranches suivent l'horloge (pas le dernier rendu) :
/// le battement ne bouge que quand une étape arrive ou qu'une tranche passe.
pub(crate) fn beat(steps: impl IntoIterator<Item = u64>, now: u64) -> [u8; BEAT_BARS] {
    let mut bars = [0u8; BEAT_BARS];
    // La fin de la tranche en cours.
    let end = (now / BEAT_SLICE_MS + 1) * BEAT_SLICE_MS;
    let span = BEAT_SLICE_MS * BEAT_BARS as u64;
    for at in steps {
        if at >= end || at + span < end {
            continue;
        }
        let back = ((end - 1 - at) / BEAT_SLICE_MS) as usize;
        if back < BEAT_BARS {
            let bar = &mut bars[BEAT_BARS - 1 - back];
            *bar = bar.saturating_add(1);
        }
    }
    bars
}

// ---------------------------------------------------------------------------
// Ensuite : ce qui va se passer
// ---------------------------------------------------------------------------

/// Un morceau de phrase ; `true` : en évidence (un identifiant de tâche).
pub(crate) type Phrase = Vec<(String, bool)>;

fn phrase(parts: &[(&str, bool)]) -> Phrase {
    parts.iter().map(|(t, b)| ((*t).to_owned(), *b)).collect()
}

/// Les prochaines étapes d'une intention, calculées depuis l'état : ce qui
/// t'attend d'abord, puis le pipeline de chaque tâche, la plus avancée en tête.
pub(crate) fn next_steps(s: &ProjectState, intent: IntentId, agents: &[AgentInfo]) -> Vec<Phrase> {
    let Some(it) = s.intents.get(&intent) else { return Vec::new() };
    let mut out: Vec<Phrase> = Vec::new();

    let open: Vec<_> = s.open_decisions().filter(|d| s.intent_of(d) == Some(intent)).collect();
    if let Some(d) = open.first() {
        let task = d.task.map(|t| t.to_string()).unwrap_or_default();
        let has_task = !task.is_empty();
        let p = match d.kind {
            _ if open.len() > 1 => vec![(format!("Ton tour : {} décisions t’attendent", open.len()), false)],
            DecisionKind::Plan => phrase(&[("Ton tour : lancer le plan", false)]),
            DecisionKind::Delivery => phrase(&[("Ton tour : valider la livraison", false)]),
            DecisionKind::Question if !has_task => phrase(&[("Ton tour : répondre au manager", false)]),
            DecisionKind::Quota => phrase(&[("Ton tour : une limite d’abonnement est atteinte", false)]),
            DecisionKind::Review => phrase(&[("Ton tour : relire ", false), (&task, true)]),
            DecisionKind::Merge => phrase(&[("Ton tour : la fusion de ", false), (&task, true)]),
            DecisionKind::Budget if !has_task => phrase(&[("Ton tour : l’intention a atteint son plafond", false)]),
            DecisionKind::Budget => phrase(&[("Ton tour : le budget de ", false), (&task, true)]),
            DecisionKind::Fail => phrase(&[("Ton tour : l’échec de ", false), (&task, true)]),
            DecisionKind::Stuck if !has_task => phrase(&[("Ton tour : le chien de garde a arrêté un agent", false)]),
            DecisionKind::Stuck => phrase(&[("Ton tour : le chien de garde a arrêté ", false), (&task, true)]),
            DecisionKind::Question => phrase(&[("Ton tour : la question de ", false), (&task, true)]),
            _ if has_task => phrase(&[("Ton tour : la permission demandée par ", false), (&task, true)]),
            _ => phrase(&[("Ton tour : une permission", false)]),
        };
        out.push(p);
    }

    let checks: Vec<&str> = s.checks.as_ref().map_or_else(Vec::new, |c| c.commands().iter().map(|(g, _)| g.label()).collect());
    let checks_text = match checks.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} et {last}", rest.join(", ")),
    };
    let mut tasks: Vec<&Task> = it.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
    // La plus avancée d'abord (à étape égale, dans l'ordre du plan).
    tasks.sort_by_key(|t| std::cmp::Reverse(effective_stage(t, agent_on(agents, t.id))));
    let any_draft = tasks.iter().any(|t| t.stage == Stage::Draft);
    let by_reviewer = format!(" par {}", s.policy.reviewer.label());
    for t in tasks {
        let id = t.id.to_string();
        match effective_stage(t, agent_on(agents, t.id)) {
            Stage::Merged | Stage::Draft => {}
            Stage::Approved => out.push(phrase(&[("Fusion de ", false), (&id, true), (" par Atlas Editor", false)])),
            Stage::Review => out.push(phrase(&[("Fusion de ", false), (&id, true), (" si la relecture passe", false)])),
            Stage::Verifying => out.push(phrase(&[("Relecture croisée de ", false), (&id, true), (&by_reviewer, false)])),
            Stage::Running => {
                if !checks_text.is_empty() {
                    out.push(phrase(&[("Vérifs de ", false), (&id, true), (&format!(" : {checks_text}, par Atlas Editor"), false)]));
                }
                out.push(phrase(&[("Relecture croisée de ", false), (&id, true), (&by_reviewer, false)]));
            }
            Stage::Ready => {
                let deps: Vec<String> = t.depends_on.iter().filter(|d| !s.task_done(**d)).map(ToString::to_string).collect();
                let mut p = vec![(id.clone(), true)];
                match deps.as_slice() {
                    [] => p.push((" démarre dès qu’une session est libre".to_owned(), false)),
                    [one] => {
                        p.push((" démarre quand ".to_owned(), false));
                        p.push((one.clone(), true));
                        p.push((" est fusionnée".to_owned(), false));
                    }
                    many => {
                        p.push((" démarre quand ".to_owned(), false));
                        p.push((many.join(", "), true));
                        p.push((" sont fusionnées".to_owned(), false));
                    }
                }
                out.push(p);
            }
        }
    }
    if any_draft && !out.iter().any(|p| p.first().is_some_and(|(t, _)| t.starts_with("Ton tour"))) {
        out.insert(0, phrase(&[("Ton tour : lancer le plan", false)]));
    }
    if out.is_empty() && !it.tasks.is_empty() {
        out.push(phrase(&[("Tout est fusionné : rien d’autre en vue", false)]));
    }
    out.truncate(NEXT_STEPS);
    out
}

/// L'étape où en est vraiment une tâche : un agent qui y travaille compte
/// plus que l'étape notée (une session relancée sur une tâche « prête »).
fn effective_stage(t: &Task, agent: Option<&AgentInfo>) -> Stage {
    match agent.map(|a| a.kind) {
        Some(AgentKind::Session) => Stage::Running,
        Some(AgentKind::Reviewer) => Stage::Review,
        _ => t.stage,
    }
}

// ---------------------------------------------------------------------------
// Ce que Git sait : commits de fusion, ampleur des diffs relus
// ---------------------------------------------------------------------------

/// Lu hors du thread de l'interface et gardé, une fois par tâche.
#[derive(Default)]
struct GitFacts {
    root: PathBuf,
    /// Les tâches fusionnées dont on a demandé le commit.
    asked: Vec<TaskId>,
    merges: HashMap<TaskId, String>,
    /// L'ampleur du diff d'une tâche en relecture (`None` : en lecture ou illisible).
    stats: HashMap<TaskId, Option<DiffStats>>,
}

thread_local! {
    static FACTS: RefCell<GitFacts> = RefCell::new(GitFacts::default());
}

/// Un rafraîchissement par seconde est déjà demandé.
static TICKING: AtomicBool = AtomicBool::new(false);

impl Workspace {
    /// Demande à Git (en arrière-plan) ce qui manque : le commit de fusion des
    /// tâches fusionnées, l'ampleur du diff des tâches relues.
    fn learn_git_facts(&self, merged: Vec<TaskId>, reviewed: Vec<TaskId>, cx: &mut Context<Self>) {
        let root = self.engine.root().to_path_buf();
        let (ask_merges, ask_stats) = FACTS.with_borrow_mut(|f| {
            if f.root != root {
                *f = GitFacts { root: root.clone(), ..GitFacts::default() };
            }
            let ask_merges = merged.iter().any(|t| !f.asked.contains(t));
            if ask_merges {
                let fresh: Vec<TaskId> = merged.iter().copied().filter(|t| !f.asked.contains(t)).collect();
                f.asked.extend(fresh);
            }
            let ask_stats: Vec<TaskId> = reviewed.into_iter().filter(|t| !f.stats.contains_key(t)).collect();
            for t in &ask_stats {
                f.stats.insert(*t, None);
            }
            (ask_merges.then(|| f.asked.clone()), ask_stats)
        });
        if ask_merges.is_none() && ask_stats.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let read_root = root.clone();
            let (merges, stats) = cx
                .background_executor()
                .spawn(async move {
                    let merges = ask_merges.map(|tasks| git::live_merges(&read_root, &tasks).unwrap_or_default());
                    let stats: Vec<(TaskId, Option<DiffStats>)> =
                        ask_stats.into_iter().map(|t| (t, git::task_diff(&read_root, t).ok().map(|files| DiffStats::of(&files)))).collect();
                    (merges, stats)
                })
                .await;
            FACTS.with_borrow_mut(|f| {
                if f.root != root {
                    return;
                }
                for (sha, task) in merges.into_iter().flatten() {
                    f.merges.entry(task).or_insert_with(|| sha[..sha.len().min(7)].to_owned());
                }
                f.stats.extend(stats);
            });
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }
}

/// Tant qu'un agent travaille, le panneau se redessine une fois par seconde
/// (les durées avancent) ; au repos, rien n'est demandé.
fn tick_each_second(cx: &mut Context<Workspace>) {
    if TICKING.swap(true, Ordering::Relaxed) {
        return;
    }
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        TICKING.store(false, Ordering::Relaxed);
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
}

// ---------------------------------------------------------------------------
// Le panneau
// ---------------------------------------------------------------------------

/// Une tâche telle que le panneau la montre.
struct Row {
    task: Task,
    nodes: [Node; 4],
}

impl Workspace {
    /// Le panneau d'avancement d'une intention.
    pub(crate) fn render_progress(&mut self, id: IntentId, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let agents = self.live_agents();
        let data = self.read(|s| {
            let intent = s.intents.get(&id)?;
            let rows: Vec<Row> = intent
                .tasks
                .iter()
                .filter_map(|t| s.tasks.get(t))
                .map(|t| Row { task: t.clone(), nodes: chain(s, t, agent_on(&agents, t.id)) })
                .collect();
            let archived = intent.tasks.len() - rows.len();
            let started = rows.iter().filter(|r| r.task.stage > Stage::Draft).map(|r| r.task.created_at).min();
            let next = next_steps(s, id, &agents);
            Some((rows, archived, started, intent.finished_at, intent.status, next))
        });
        let Some((rows, archived, started, finished, status, next)) = data else { return div().into_any_element() };
        let manager_live = agents.iter().any(|a| a.kind == AgentKind::Manager && a.target == id.to_string());

        if rows.is_empty() && archived == 0 {
            if manager_live {
                tick_each_second(cx);
            }
            return before_plan(status, manager_live).into_any_element();
        }

        let withdrawn = rows.iter().filter(|r| r.task.withdrawn()).count();
        let total = rows.len() + archived - withdrawn;
        let merged = archived + rows.iter().filter(|r| r.task.done() && !r.task.withdrawn()).count();
        let at_work: Vec<&AgentInfo> = rows.iter().filter_map(|r| agent_on(&agents, r.task.id)).collect();
        let live = !at_work.is_empty() || manager_live;
        if live {
            tick_each_second(cx);
        }

        // Ce que Git doit encore dire : commits de fusion, ampleur des diffs relus.
        let merged_ids: Vec<TaskId> = rows.iter().filter(|r| r.task.stage == Stage::Merged).map(|r| r.task.id).collect();
        let reviewed: Vec<TaskId> = at_work.iter().filter(|a| a.kind == AgentKind::Reviewer).filter_map(|a| a.target.parse().ok()).collect();
        self.learn_git_facts(merged_ids, reviewed, cx);

        let open = self.review.as_ref().map(|r| r.task);
        let offset = local_offset_minutes();

        // En-tête : le titre, « En direct », puis le grand chiffre.
        let since = started.map(|at| {
            let end = finished.filter(|_| status.is_closed()).unwrap_or(now);
            format!("{} {}", if status.is_closed() { "en" } else { "depuis" }, ui::elapsed(end.saturating_sub(at)))
        });
        let sessions = at_work.iter().filter(|a| a.kind == AgentKind::Session).count();
        let reviews = at_work.len() - sessions;
        let workers = match at_work.len() {
            0 if merged == total => "tout est fusionné".to_owned(),
            0 => "personne au travail".to_owned(),
            n => format!("{} au travail", ui::plural(n, "agent")),
        };
        let header = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(sp::S4))
                    .child(ui::display("Avancement", PANEL_TITLE))
                    .child(if live { live_tag("progress-live").into_any_element() } else {
                        div()
                            .text_size(u(text::XS))
                            .font_features(theme::tabular())
                            .text_color(theme::text_disabled())
                            .children(since)
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(u(sp::S7 - 2.))
                    .mt(u(sp::S7 + 2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .font_family(theme::FONT_DISPLAY)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_size(u(BIG_FIGURE))
                            .line_height(relative(0.9))
                            .font_features(theme::tabular())
                            .child(div().text_color(theme::text_primary()).child(merged.to_string()))
                            .child(div().text_color(theme::text_disabled()).child(format!("/{total}"))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .pb(u(sp::S2))
                            .text_size(u(text::SM))
                            .line_height(relative(1.35))
                            .child(div().text_color(theme::text_tertiary()).child(format!("{} {}", ui::plural_word(merged.max(1), "tâche"), ui::plural_word(merged.max(1), "fusionnée"))))
                            .child(div().text_color(theme::text_disabled()).child(workers)),
                    ),
            );

        // La chaîne : une ligne par tâche, cliquable (ouvre sa revue).
        let chain_el = div()
            .flex()
            .flex_col()
            .mt(u(sp::S7))
            .child(
                div().flex().items_center().h(u(sp::S8)).child(div().w(u(CHAIN_ID_W)).flex_none()).children(
                    STEPS.map(|t| div().flex_1().min_w_0().text_center().text_size(u(text::XS)).text_color(theme::text_disabled()).child(t)),
                ),
            )
            .when(archived > 0, |c| c.child(archived_row(archived)))
            .children(rows.iter().map(|r| chain_row(r, open == Some(r.task.id), cx)));

        // À l'établi : une carte par agent au travail.
        let workbench = (!at_work.is_empty()).then(|| {
            let detail = [
                (sessions > 0).then(|| ui::plural(sessions, "session")),
                (reviews > 0).then(|| ui::plural(reviews, "relecture")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            div().flex().flex_col().gap(u(sp::S5)).mt(u(sp::S9)).child(ui::eyebrow("À l’établi", Some(detail))).children(at_work.iter().enumerate().map(|(i, a)| {
                let task = rows.iter().find(|r| r.task.id.to_string() == a.target).map(|r| &r.task);
                match a.kind {
                    AgentKind::Reviewer => review_card(i, a, task, now, cx),
                    _ => session_card(i, a, task, now, offset, cx),
                }
            }))
        });
        // Personne au travail alors qu'il reste à faire : dire pourquoi, en une ligne.
        let idle = (at_work.is_empty() && merged < total && status == IntentStatus::Planned).then(|| {
            let why = self.agents.start_blocker().map_or_else(|| "Les tâches prêtes partent dès qu’une session est libre.".to_owned(), |b| ui::capitalize(&b.long));
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S4))
                .mt(u(sp::S9))
                .child(ui::eyebrow("À l’établi", None))
                .child(div().text_size(u(text::SM)).line_height(relative(1.45)).text_color(theme::text_tertiary()).child(format!("Personne pour l’instant. {why}")))
        });

        // Les tâches fusionnées, en lignes compactes (les plus récentes d'abord).
        let mut done: Vec<&Task> = rows.iter().map(|r| &r.task).filter(|t| t.stage == Stage::Merged).collect();
        done.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        let more = done.len().saturating_sub(MERGED_ROWS);
        let merges = FACTS.with_borrow(|f| f.merges.clone());
        let merged_rows = (!done.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .mt(u(sp::S5))
                .children(done.iter().take(MERGED_ROWS).map(|t| merged_row(t, merges.get(&t.id).cloned(), now, cx)))
                .when(more > 0, |c| {
                    c.child(div().pl(u(sp::S7)).text_size(u(text::XS)).text_color(theme::text_disabled()).child(format!("et {} de plus", ui::plural(more, "fusionnée"))))
                })
        });

        let next_el = (!next.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S5))
                .mt(u(sp::S9))
                .child(ui::eyebrow("Ensuite", None))
                .children(next.iter().enumerate().map(|(i, p)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S5))
                        .child(ui::step_number(i + 1))
                        .child(div().flex_1().min_w_0().text_size(u(text::SM)).line_height(relative(1.4)).text_color(theme::text_tertiary()).child(phrase_text(p)))
                }))
        });

        div()
            .id("progress")
            .size_full()
            .overflow_y_scroll()
            .bg(theme::bg_panel())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(u(sp::S8))
                    .pt(u(sp::S9))
                    .pb(u(sp::S8))
                    .child(header)
                    .child(chain_el)
                    .children(workbench)
                    .children(idle)
                    .children(merged_rows)
                    .children(next_el),
            )
            .into_any_element()
    }
}

/// « ● En direct » : un agent tourne.
fn live_tag(id: &'static str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .text_size(u(text::XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tone::Running.solid())
        .child(ui::pulse(id, div().size(u(7.)).rounded_full().bg(Tone::Running.solid())))
        .child("En direct")
}

/// Une phrase dont les identifiants sont en évidence.
fn phrase_text(p: &Phrase) -> StyledText {
    const TURN: &str = "Ton tour";
    let mut text = String::new();
    let mut marks = Vec::new();
    // « Ton tour » en ambre : c'est à toi.
    if p.first().is_some_and(|(t, _)| t.starts_with(TURN)) {
        marks.push((0..TURN.len(), HighlightStyle { color: Some(ui::hsla(Tone::Attention.text())), font_weight: Some(FontWeight::MEDIUM), ..Default::default() }));
    }
    for (part, strong) in p {
        let start = text.len();
        text.push_str(part);
        if *strong {
            marks.push((
                start..text.len(),
                HighlightStyle { color: Some(ui::hsla(theme::text_secondary())), font_weight: Some(FontWeight::MEDIUM), ..Default::default() },
            ));
        }
    }
    StyledText::new(text).with_highlights(marks)
}

/// Un point de la chaîne.
fn node_el(node: Node, id: ElementId) -> AnyElement {
    let color = node.color();
    match node {
        Node::Done => div().flex_none().size(u(NODE)).rounded_full().bg(color).into_any_element(),
        Node::Failed => div().flex_none().size(u(NODE - 2.)).rounded(u(2.)).bg(color).into_any_element(),
        Node::Pending => div().flex_none().size(u(NODE)).rounded_full().border(u(2.)).border_color(color).bg(theme::bg_panel()).into_any_element(),
        Node::Now { live: true, .. } => ui::pulse(id, ring(color)).into_any_element(),
        Node::Now { .. } | Node::Waiting => ring(color).into_any_element(),
    }
}

/// L'anneau « en cours » : un cerceau, un cœur plein et un halo.
fn ring(color: gpui_kit::Rgba) -> Div {
    halo(
        color,
        NODE + sp::S4,
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(u(NODE))
            .rounded_full()
            .border(u(2.))
            .border_color(color)
            .bg(theme::bg_panel())
            .child(div().size(u(4.)).rounded_full().bg(color)),
    )
}

/// Un halo rond autour d'un point (GPUI ne garde pas le rayon d'une ombre
/// élargie : le halo est un disque, sous le point).
fn halo(color: gpui_kit::Rgba, outer: f32, inner: Div) -> Div {
    div().flex().flex_none().items_center().justify_center().size(u(outer)).rounded_full().bg(theme::halo_color(color)).child(inner)
}

/// Une case de la chaîne : le trait qui la relie à la précédente (teinté
/// par elle) et à la suivante (teinté par la suivante), puis le point.
fn chain_cell(nodes: &[Node; 4], i: usize, id: ElementId) -> Div {
    let line = |node: Node| {
        div()
            .absolute()
            .top(u((NODE - 2.) / 2.))
            .h(u(2.))
            .w(relative(0.5))
            .bg(node.color())
            .when(node != Node::Pending, |d| d.opacity(0.55))
    };
    div()
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .h(u(NODE))
        .when(i > 0, |d| d.child(line(nodes[i]).left_0()))
        .when(i < 3, |d| d.child(line(nodes[i + 1]).right_0()))
        .child(node_el(nodes[i], id))
}

fn chain_row(r: &Row, selected: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let id = r.task.id;
    let state = r
        .nodes
        .iter()
        .enumerate()
        .rev()
        .find(|(_, n)| **n != Node::Pending)
        .map_or("à venir".to_owned(), |(i, n)| match n {
            Node::Done if i < 3 => format!("{} faite", STEPS[i].to_lowercase()),
            n => n.word(i).to_owned(),
        });
    div()
        .id(SharedString::from(format!("chain-{id}")))
        .flex()
        .items_center()
        .h(u(CHAIN_ROW_H))
        .mx(u(-sp::S3))
        .px(u(sp::S3))
        .rounded(u(radius::SM))
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::bg_selected()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover())))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(format!("{id} · {} — {}. Clic : sa revue.", r.task.title, ui::capitalize(&state))))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(
            div()
                .w(u(CHAIN_ID_W))
                .flex_none()
                .font_family(theme::font_mono())
                .text_size(u(text::XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected { theme::text_primary() } else { theme::text_tertiary() })
                .child(id.to_string()),
        )
        .children((0..4).map(|i| chain_cell(&r.nodes, i, ElementId::from((SharedString::from(format!("node-{id}")), i)))))
        .into_any_element()
}

/// Les tâches archivées : fusionnées, plus en mémoire.
fn archived_row(n: usize) -> Div {
    let done = [Node::Done; 4];
    div()
        .flex()
        .items_center()
        .h(u(CHAIN_ROW_H))
        .child(div().w(u(CHAIN_ID_W)).flex_none().text_size(u(text::XS)).text_color(theme::text_disabled()).child(format!("+{n}")))
        .children((0..4).map(|i| chain_cell(&done, i, ElementId::from(("node-archived", i)))))
}

/// « 3:12 », « 1:03:12 » : une durée d'agent, en chiffres qui avancent.
pub(crate) fn clock(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=3599 => format!("{}:{:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60),
    }
}

/// « 14:16 » : l'heure locale d'une étape.
fn hour(at: u64, offset: i32) -> String {
    let minutes = (at / 60_000) as i64 + i64::from(offset);
    let m = minutes.rem_euclid(24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// L'en-tête d'une carte d'agent : la marque, qui, sur quoi, depuis combien de temps.
fn agent_head(who: Identity, name: &str, task_line: String, ms: u64) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .child(ui::brand_tile(who, BRAND_TILE, 18.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(3.))
                .child(div().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.2)).text_color(theme::text_primary()).child(name.to_owned()))
                .child(div().truncate().text_size(u(text::XS)).line_height(relative(1.2)).text_color(theme::text_tertiary()).child(task_line)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_end()
                .gap(u(sp::S1))
                .child(
                    div()
                        .font_family(theme::font_mono())
                        .text_size(u(text::MD))
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(theme::tabular())
                        .line_height(relative(1.))
                        .text_color(theme::text_primary())
                        .child(clock(ms)),
                )
                .child(div().text_size(u(text::XS)).line_height(relative(1.)).text_color(theme::text_disabled()).child("durée")),
        )
}

/// « T-4 · Brancher le cache dans le chargeur ».
fn task_line(a: &AgentInfo, task: Option<&Task>) -> String {
    let title = task.map_or(a.title.as_str(), |t| t.title.as_str());
    let line = if title.is_empty() { a.target.clone() } else { format!("{} · {title}", a.target) };
    // Son modèle et son effort d'abord : la ligne se coupe à droite.
    match &a.choice {
        Some(choice) => format!("{choice} — {line}"),
        None => line,
    }
}

/// La carte d'un agent : cliquable, elle ouvre la revue de sa tâche.
fn agent_frame(key: &str, i: usize, task: Option<TaskId>, cx: &mut Context<Workspace>) -> gpui_kit::Stateful<Div> {
    div()
        .id((SharedString::from(key.to_owned()), i))
        .flex()
        .flex_col()
        .px(u(sp::S7))
        .py(u(sp::S6 + 2.))
        .rounded(u(radius::XL - 2.))
        .bg(theme::bg_raised())
        .shadow(theme::shadow(2))
        .when_some(task, |d, task| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active()))
                .tooltip(ui::tooltip(format!("Ouvrir la revue de {task}")))
                .on_click(cx.listener(move |this, _, w, cx| this.go_review(task, w, cx)))
        })
}

/// Une session au travail : durée, battement, budget, dernières étapes.
fn session_card(i: usize, a: &AgentInfo, task: Option<&Task>, now: u64, offset: i32, cx: &mut Context<Workspace>) -> AnyElement {
    let bars = beat(a.steps.iter().map(|s| s.at), now);
    let peak = bars.iter().copied().max().unwrap_or(0).max(3);
    let beat_el = div().flex().items_end().gap(u(sp::S1)).h(u(BEAT_H)).mt(u(sp::S7 - 2.)).children(bars.iter().enumerate().map(|(k, n)| {
        let recent = k >= BEAT_BARS - BEAT_RECENT;
        let bar = div().flex_1().rounded(u(1.5)).bg(Tone::Running.solid());
        if *n == 0 {
            bar.h(u(2.)).opacity(0.15)
        } else {
            bar.h(relative((f32::from(*n) / f32::from(peak)).clamp(0.15, 1.))).opacity(if recent { 0.9 } else { 0.3 })
        }
    }));
    let beat_legend = div()
        .flex()
        .justify_between()
        .mt(u(sp::S3))
        .text_size(u(text::XS))
        .line_height(relative(1.))
        .child(div().text_color(theme::text_disabled()).child("activité · 3 min"))
        .child(div().text_color(Tone::Running.solid()).child("maintenant"));

    let budget = task.filter(|t| t.budget > 0).map(|t| {
        let pct = (t.spent as f32 / t.budget as f32).clamp(0., 1.);
        let unit = if t.lane == Lane::Subscription { " jetons" } else { "" };
        div()
            .flex()
            .flex_col()
            .mt(u(sp::S7 - 2.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_baseline()
                    .text_size(u(text::XS))
                    .child(div().text_color(theme::text_tertiary()).child("Budget"))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(sp::S2))
                            .child(div().font_weight(FontWeight::SEMIBOLD).font_features(theme::tabular()).text_color(theme::text_primary()).child(t.lane.format(t.spent)))
                            .child(div().text_color(theme::text_disabled()).child(format!("/ {}{unit}", t.lane.format(t.budget)))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .h(u(sp::S4))
                    .mt(u(7.))
                    .rounded(u(radius::XS))
                    .bg(theme::bg_active())
                    .overflow_hidden()
                    .child(div().absolute().left_0().top_0().bottom_0().w(relative(pct)).rounded(u(radius::XS)).bg(theme::meter_fill())),
            )
            .child(div().flex().justify_between().items_start().h(u(5.)).mt(u(3.)).children((0..RULER_TICKS).map(|k| {
                div().w(u(1.)).h(u(if k % 5 == 0 { 5. } else { 3. })).bg(theme::text_disabled())
            })))
    });

    let waiting = a.steps.is_empty().then(|| div().mt(u(sp::S6)).text_size(u(text::SM)).text_color(theme::text_tertiary()).child("Elle démarre…"));
    let stop = a.target.parse::<TaskId>().ok().map(|task| div().flex().justify_end().mt(u(sp::S5)).child(stop_button(i, task, cx)));

    agent_frame("agent", i, a.target.parse().ok(), cx)
        .child(agent_head(Identity::Claude, "Session Claude", task_line(a, task), now.saturating_sub(a.started_at)))
        .child(beat_el)
        .child(beat_legend)
        .children(budget)
        .children(trail(&a.steps, TRAIL_STEPS, offset).map(|t| t.mt(u(sp::S7 - 2.))))
        .children(waiting)
        .children(stop)
        .into_any_element()
}

/// « Arrêter » sur la carte d'un agent au travail : sa tâche s'arrête et attend « Relancer ».
pub(crate) fn stop_button(i: usize, task: TaskId, cx: &mut Context<Workspace>) -> gpui_kit::Stateful<Div> {
    ui::button_icon(SharedString::from(format!("stop-{task}-{i}")), IconName::Pause, "Arrêter", ui::ButtonKind::Ghost, true)
        .tooltip(ui::tooltip("Arrête sa session tout de suite ; « Relancer », dans sa revue, la reprend"))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.stop_task(task, cx);
        }))
}

/// Les dernières étapes d'un agent sur un fil pointillé, la plus récente en
/// bas (en cyan), horodatées. Partagé par l'avancement et la revue.
pub(crate) fn trail(steps: &[zyvro_engine::Step], count: usize, offset: i32) -> Option<Div> {
    let shown = &steps[steps.len().saturating_sub(count)..];
    let last = shown.len().checked_sub(1)?;
    Some(
        div()
            .relative()
            .flex()
            .flex_col()
            // Le fil pointillé qui relie les étapes.
            .child(div().absolute().left(u(7.)).top(u(TRAIL_ROW_H / 2.)).bottom(u(TRAIL_ROW_H / 2.)).border_l_2().border_dashed().border_color(theme::bg_active()))
            .children(shown.iter().enumerate().map(|(k, step)| {
                let current = k == last;
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S5))
                    .h(u(TRAIL_ROW_H))
                    .child(
                        div().w(u(sp::S7)).flex_none().flex().justify_center().child(if current {
                            halo(Tone::Running.solid(), sp::S4 + sp::S3, div().size(u(sp::S4)).rounded_full().bg(Tone::Running.solid()))
                        } else {
                            div().size(u(sp::S4)).rounded_full().bg(theme::text_disabled())
                        }),
                    )
                    .child(step_text(&step.text, current))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::font_mono())
                            .text_size(u(text::XS))
                            .font_features(theme::tabular())
                            .text_color(theme::text_disabled())
                            .child(hour(step.at, offset)),
                    )
            })),
    )
}

/// Une étape : le verbe, puis le chemin ou la commande en chasse fixe.
fn step_text(t: &str, current: bool) -> Div {
    let code_color = if current { Tone::Running.text() } else { theme::text_primary() };
    let row = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_baseline()
        .gap(u(sp::S2))
        .overflow_hidden()
        .text_size(u(text::SM))
        .text_color(if current { theme::text_primary() } else { theme::text_secondary() });
    let verb = ["Lit ", "Modifie ", "Écrit ", "Lance ", "Édite "].into_iter().find(|v| t.starts_with(v));
    match verb {
        Some(v) => row
            .child(div().flex_none().child(v.trim_end().to_owned()))
            .child(div().min_w_0().truncate().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(code_color).child(t[v.len()..].to_owned())),
        None => row.child(div().min_w_0().truncate().child(t.to_owned())),
    }
}

/// Une relecture au travail : plus compacte, elle dit ce qu'elle relit.
fn review_card(i: usize, a: &AgentInfo, task: Option<&Task>, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let task_id: Option<TaskId> = a.target.parse().ok();
    let stats = task_id.and_then(|t| FACTS.with_borrow(|f| f.stats.get(&t).copied().flatten()));
    let what = match (stats, a.step()) {
        (Some(s), _) if s.files > 0 => div().flex_1().min_w_0().truncate().child(format!("Relit le diff · {}", s.label())),
        (_, Some(step)) => step_text(&step.text, false),
        _ => div().flex_1().min_w_0().truncate().child("Relit le diff de la session"),
    };
    agent_frame("agent", i, task_id, cx)
        .py(u(sp::S6))
        .child(agent_head(Identity::of(a.provider), &format!("Relecture {}", a.provider.label()), task_line(a, task), now.saturating_sub(a.started_at)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .mt(u(sp::S5))
                .text_size(u(text::SM))
                .text_color(theme::text_secondary())
                .child(ui::pulse(("review-live", i), halo(Tone::Review.solid(), 7. + sp::S3, div().size(u(7.)).rounded_full().bg(Tone::Review.solid()))))
                .child(what),
        )
        .into_any_element()
}

/// « ⑂ T-3 fusionnée il y a 6 min      a41c2e9 ».
fn merged_row(t: &Task, sha: Option<String>, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let id = t.id;
    div()
        .id(SharedString::from(format!("merged-{id}")))
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S7))
        .py(u(sp::S5))
        .rounded(u(radius::XL - 2.))
        .bg(theme::success_wash())
        .cursor_pointer()
        .hover(|s| s.bg(Tone::Success.subtle()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(format!("{id} · {} — clic : sa revue", t.title)))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(ui::icon(IconName::Merge, 16., Tone::Success.solid()))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_baseline()
                .gap(u(sp::S2))
                .text_size(u(text::SM))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(id.to_string()))
                .child(div().flex_none().text_color(theme::text_secondary()).child("fusionnée"))
                .child(div().truncate().text_color(theme::text_tertiary()).child(ui::ago(t.updated_at, now))),
        )
        .when_some(sha, |d, sha| d.child(div().flex_none().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(theme::text_disabled()).child(sha)))
        .into_any_element()
}

/// Avant le plan : le manager découpe encore l'intention en tâches. Une
/// chaîne en squelette montre ce qui viendra.
fn before_plan(status: IntentStatus, manager_live: bool) -> Div {
    let body = match status {
        IntentStatus::Open if manager_live => "Le manager lit ton intention : son plan de tâches s’affichera ici, avec leur avancement.",
        IntentStatus::Open => "Pas encore de plan. Quand le manager en propose un, chaque tâche s’affiche ici avec son avancement.",
        _ => "Aucune tâche : cette intention s’est réglée dans la conversation.",
    };
    let ghost = [Node::Pending; 4];
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_panel())
        .px(u(sp::S8))
        .pt(u(sp::S9))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(ui::display("Avancement", PANEL_TITLE))
                .when(manager_live, |d| d.child(live_tag("progress-live"))),
        )
        .child(div().mt(u(sp::S6)).text_size(u(text::SM)).line_height(relative(1.5)).text_color(theme::text_tertiary()).child(body))
        .child(
            div()
                .flex()
                .flex_col()
                .mt(u(sp::S8))
                .opacity(0.6)
                .child(div().flex().items_center().h(u(sp::S8)).child(div().w(u(CHAIN_ID_W)).flex_none()).children(
                    STEPS.map(|t| div().flex_1().min_w_0().text_center().text_size(u(text::XS)).text_color(theme::text_disabled()).child(t)),
                ))
                .children((0..3).map(|k| {
                    div()
                        .flex()
                        .items_center()
                        .h(u(CHAIN_ROW_H))
                        .child(div().w(u(CHAIN_ID_W)).flex_none().child(ui::skeleton(Some(22.), 8.)))
                        .children((0..4).map(|i| chain_cell(&ghost, i, ElementId::from((SharedString::from(format!("ghost-{k}")), i)))))
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use zyvro_core::work::{Intent, Role};

    fn task(id: u32, stage: Stage) -> Task {
        Task {
            id: TaskId(id),
            intent: IntentId(6),
            title: format!("Tâche {id}"),
            brief: String::new(),
            role: Role::Implementer,
            lane: Lane::Subscription,
            budget: 300_000,
            spent: 38_000,
            depends_on: Vec::new(),
            stage,
            flag: None,
            gates: Default::default(),
            agent: None,
            activity: None,
            summary: None,
            report: None,
            closed: None,
            model: None,
            effort: None,
            choice_why: None,
            touches: Vec::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn agent(kind: AgentKind, target: &str) -> AgentInfo {
        AgentInfo { kind, provider: zyvro_core::cost::Provider::Claude, choice: None, name: "a".into(), target: target.into(), title: String::new(), started_at: 0, tokens: 0, steps: Vec::new(), last_output: 0 }
    }

    #[test]
    fn la_chaine_suit_la_tache_et_son_agent() {
        let s = ProjectState::default();
        let running = task(4, Stage::Running);
        let live = agent(AgentKind::Session, "T-4");
        assert_eq!(chain(&s, &running, Some(&live)), [Node::Now { tone: Tone::Running, live: true }, Node::Pending, Node::Pending, Node::Pending]);

        let review = task(5, Stage::Review);
        let codex = agent(AgentKind::Reviewer, "T-5");
        assert_eq!(chain(&s, &review, Some(&codex)), [Node::Done, Node::Done, Node::Now { tone: Tone::Review, live: true }, Node::Pending]);

        let merged = task(3, Stage::Merged);
        assert_eq!(chain(&s, &merged, None), [Node::Done; 4]);

        assert_eq!(chain(&s, &task(6, Stage::Ready), None), [Node::Pending; 4]);
    }

    #[test]
    fn le_battement_compte_les_etapes_par_tranche() {
        let now = 600_000 + 2_000;
        // La tranche en cours (600–606 s) est la dernière barre.
        let bars = beat([601_000, 600_500, 594_000, 420_000, 700_000], now);
        assert_eq!(bars[BEAT_BARS - 1], 2);
        assert_eq!(bars[BEAT_BARS - 2], 1);
        // 420 s : hors des 3 minutes (fenêtre 426–606 s).
        assert_eq!(bars.iter().map(|b| u32::from(*b)).sum::<u32>(), 3);
    }

    #[test]
    fn ensuite_annonce_la_suite_du_pipeline() {
        let mut s = ProjectState::default();
        let intent = Intent {
            id: IntentId(6),
            text: "x".into(),
            author: zyvro_core::Actor::Human,
            status: IntentStatus::Planned,
            created_at: 0,
            tasks: vec![TaskId(3), TaskId(4), TaskId(5), TaskId(6)],
            messages: Vec::new(),
            manager_read: 0,
            finished_at: None,
            name: None,
            named_by: None,
            milestone: None,
            budget: None,
        };
        s.intents.insert(intent.id, intent);
        s.tasks.insert(TaskId(3), task(3, Stage::Merged));
        s.tasks.insert(TaskId(4), task(4, Stage::Running));
        s.tasks.insert(TaskId(5), task(5, Stage::Review));
        let mut t6 = task(6, Stage::Ready);
        t6.depends_on = vec![TaskId(4)];
        s.tasks.insert(TaskId(6), t6);
        let text = |p: &Phrase| p.iter().map(|(t, _)| t.as_str()).collect::<String>();
        let next: Vec<String> = next_steps(&s, IntentId(6), &[]).iter().map(text).collect();
        assert_eq!(next, ["Fusion de T-5 si la relecture passe", "Relecture croisée de T-4 par Codex", "T-6 démarre quand T-4 est fusionnée"]);
    }

    #[test]
    fn durees_et_heures() {
        assert_eq!(clock(192_000), "3:12");
        assert_eq!(clock(3_792_000), "1:03:12");
        assert_eq!(hour(14 * 3_600_000 + 16 * 60_000, 0), "14:16");
        assert_eq!(hour(23 * 3_600_000, 120), "01:00");
    }
}
