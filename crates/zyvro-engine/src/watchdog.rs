//! Le chien de garde : ce qui tourne sans fin quand personne ne regarde.
//!
//! Un agent muet depuis longtemps (bloqué sur une commande, en attente de
//! rien), une session qui dure des heures, une tâche relancée encore et
//! encore, un manager qui replanifie sans fin ou refait ce qui est déjà
//! fusionné. Ces règles sont pures : elles lisent l'état et les agents en
//! cours, l'orchestrateur applique ce qu'elles trouvent et le dit.

use std::collections::BTreeSet;

use zyvro_core::cost::RunRole;
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{Flag, Stage, Task};
use zyvro_core::{Actor, ProjectState};

use crate::orchestrator::{AgentInfo, AgentKind};

const MINUTE_MS: u64 = 60_000;

/// Les seuils, réglables par l'environnement pour les essais
/// (`ZYVRO_WATCHDOG_SILENCE`, en secondes, pour tous les agents).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Une session sans une ligne de sortie depuis tant : bloquée. Large,
    /// car un build ou des tests longs ne disent rien pendant qu'ils tournent.
    pub session_silence_ms: u64,
    pub manager_silence_ms: u64,
    pub reviewer_silence_ms: u64,
    /// Une session qui travaille depuis tant : arrêtée.
    pub session_max_ms: u64,
    /// Sessions d'une même tâche depuis la dernière réponse de l'humain.
    pub task_runs: usize,
    /// Plans d'une même intention depuis le dernier geste de l'humain : la
    /// suite ne part plus seule.
    pub plans: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            session_silence_ms: 45 * MINUTE_MS,
            manager_silence_ms: 20 * MINUTE_MS,
            reviewer_silence_ms: 30 * MINUTE_MS,
            session_max_ms: 3 * 60 * MINUTE_MS,
            task_runs: 6,
            plans: 4,
        }
    }
}

impl Limits {
    pub fn from_env() -> Self {
        let mut limits = Limits::default();
        if let Some(secs) = std::env::var("ZYVRO_WATCHDOG_SILENCE").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|s| *s > 0) {
            let ms = secs * 1000;
            limits.session_silence_ms = ms;
            limits.manager_silence_ms = ms;
            limits.reviewer_silence_ms = ms;
        }
        limits
    }
}

/// Ce que le chien de garde a trouvé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// Un agent qui n'a rien écrit depuis `silent_ms`.
    Silent { kind: AgentKind, target: String, silent_ms: u64 },
    /// Une session qui travaille depuis `running_ms`.
    TooLong { task: TaskId, running_ms: u64 },
    /// Une tâche relancée `runs` fois depuis la dernière réponse de l'humain.
    Relaunched { task: TaskId, runs: usize },
}

/// Les agents en cours à arrêter.
pub fn agents(agents: &[AgentInfo], now: u64, limits: &Limits) -> Vec<Finding> {
    agents
        .iter()
        .filter_map(|a| {
            let silent_ms = now.saturating_sub(a.last_output.max(a.started_at));
            let limit = match a.kind {
                AgentKind::Session => limits.session_silence_ms,
                AgentKind::Manager => limits.manager_silence_ms,
                AgentKind::Reviewer => limits.reviewer_silence_ms,
            };
            if silent_ms >= limit {
                return Some(Finding::Silent { kind: a.kind, target: a.target.clone(), silent_ms });
            }
            let running_ms = now.saturating_sub(a.started_at);
            match (a.kind, a.target.parse::<TaskId>()) {
                (AgentKind::Session, Ok(task)) if running_ms >= limits.session_max_ms => Some(Finding::TooLong { task, running_ms }),
                _ => None,
            }
        })
        .collect()
}

/// Le dernier geste de l'humain sur une tâche : une réponse à l'une de ses décisions.
pub fn last_human_touch(s: &ProjectState, task: TaskId) -> u64 {
    s.decisions
        .values()
        .filter(|d| d.task == Some(task))
        .filter_map(|d| d.resolution.as_ref().filter(|r| r.by == Actor::Human).map(|r| r.at))
        .max()
        .unwrap_or(0)
}

/// Les tâches qui repartent en boucle : trop de sessions depuis que l'humain
/// s'en est occupé (retours de relecture, vérifications, limite atteinte…).
/// Une tâche déjà retenue (exception, close, fusionnée) n'y est plus.
pub fn relaunched(s: &ProjectState, limits: &Limits) -> Vec<Finding> {
    s.tasks
        .values()
        .filter(|t| t.closed.is_none() && t.stage == Stage::Ready && t.agent.is_none() && s.effective_flag(t).is_none() && t.flag != Some(Flag::Interrupted))
        .filter_map(|t| {
            let since = last_human_touch(s, t.id);
            let runs = s.costs.recent.iter().filter(|r| r.role == RunRole::Session && r.task_id() == Some(t.id) && r.started_at >= since).count();
            (runs >= limits.task_runs).then_some(Finding::Relaunched { task: t.id, runs })
        })
        .collect()
}

/// Le dernier geste de l'humain sur une intention : un message, ou une réponse
/// à une décision qui la concerne.
pub fn last_human_gesture(s: &ProjectState, intent: IntentId) -> u64 {
    let Some(i) = s.intents.get(&intent) else { return 0 };
    let said = i.messages.iter().filter(|m| m.from == Actor::Human).map(|m| m.at).max().unwrap_or(0);
    let answered = s
        .decisions
        .values()
        .filter(|d| s.intent_of(d) == Some(intent))
        .filter_map(|d| d.resolution.as_ref().filter(|r| r.by == Actor::Human).map(|r| r.at))
        .max()
        .unwrap_or(0);
    said.max(answered)
}

/// Plans engagés pour une intention depuis le dernier geste de l'humain (un
/// plan crée toutes ses tâches au même instant).
pub fn plans_since_human(s: &ProjectState, intent: IntentId) -> usize {
    let since = last_human_gesture(s, intent);
    let at: BTreeSet<u64> = s.tasks.values().filter(|t| t.intent == intent && t.created_at > since).map(|t| t.created_at).collect();
    at.len()
}

/// Un titre ramené à ses mots, pour comparer deux tâches.
fn words(title: &str) -> String {
    title.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Les tâches proposées qui refont une tâche déjà fusionnée de la même
/// intention (même titre, à la ponctuation près) : (proposée, fusionnée).
pub fn redone(s: &ProjectState, drafts: &[&Task]) -> Vec<(TaskId, TaskId)> {
    drafts
        .iter()
        .filter_map(|d| {
            let title = words(&d.title);
            s.tasks.values().find(|t| t.intent == d.intent && t.stage == Stage::Merged && words(&t.title) == title).map(|t| (d.id, t.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::Step;
    use zyvro_core::cost::Provider;

    fn agent(kind: AgentKind, target: &str, started_at: u64, last_output: u64) -> AgentInfo {
        AgentInfo {
            kind,
            provider: Provider::Claude,
            choice: None,
            name: "a".into(),
            target: target.into(),
            title: String::new(),
            started_at,
            tokens: 0,
            steps: vec![Step { at: started_at, text: "Lance cargo build".into() }],
            last_output,
        }
    }

    #[test]
    fn a_long_build_is_not_silence_but_a_dead_agent_is() {
        let limits = Limits::default();
        let now = 10 * 3_600_000;
        // Un build de 25 minutes : rien à dire.
        let building = agent(AgentKind::Session, "T-1", now - 30 * MINUTE_MS, now - 25 * MINUTE_MS);
        assert!(agents(&[building], now, &limits).is_empty());
        // Muet depuis 50 minutes : bloqué.
        let dead = agent(AgentKind::Session, "T-2", now - 60 * MINUTE_MS, now - 50 * MINUTE_MS);
        assert_eq!(agents(&[dead], now, &limits), vec![Finding::Silent { kind: AgentKind::Session, target: "T-2".into(), silent_ms: 50 * MINUTE_MS }]);
        // Un manager muet depuis 21 minutes.
        let manager = agent(AgentKind::Manager, "I-1", now - 22 * MINUTE_MS, now - 21 * MINUTE_MS);
        assert_eq!(agents(&[manager], now, &limits).len(), 1);
        // Une session bavarde depuis plus de trois heures.
        let endless = agent(AgentKind::Session, "T-3", now - 181 * MINUTE_MS, now - 1000);
        assert_eq!(agents(&[endless], now, &limits), vec![Finding::TooLong { task: TaskId(3), running_ms: 181 * MINUTE_MS }]);
    }

    #[test]
    fn a_task_that_keeps_coming_back_is_held_until_the_human_answers() {
        use zyvro_core::cost::{Run, RunOutcome, Tokens};
        use zyvro_core::decision::{Decision, DecisionKind, Resolution};
        use zyvro_core::event::{Event, EventKind};
        let mut s = ProjectState::default();
        let mut seq = 0;
        let mut apply = |s: &mut ProjectState, at: u64, kind: EventKind| {
            seq += 1;
            s.apply(&Event { seq, at, actor: Actor::System, tool: None, kind });
        };
        let mut intent = zyvro_core::work::Intent::new_for_tests(IntentId(1));
        intent.tasks = vec![TaskId(1)];
        apply(&mut s, 1, EventKind::IntentSubmitted { intent });
        apply(&mut s, 1, EventKind::PlanCommitted { intent: IntentId(1), tasks: vec![Task::new_for_tests(TaskId(1), IntentId(1))], proposed: false, replaces: Vec::new() });
        let run = |at: u64| Run {
            provider: Provider::Claude, role: RunRole::Session, agent: "t-1".into(), task: Some("T-1".into()), intent: Some("I-1".into()),
            model: None, effort: None, started_at: at, ended_at: at + 1, tokens: Tokens::default(), cost_cents: None, turns: None, outcome: RunOutcome::Failed,
        };
        let limits = Limits::default();
        for at in 10..15 {
            apply(&mut s, at, EventKind::RunRecorded { run: run(at) });
        }
        assert!(relaunched(&s, &limits).is_empty(), "cinq sessions : on laisse faire");
        apply(&mut s, 20, EventKind::RunRecorded { run: run(20) });
        assert_eq!(relaunched(&s, &limits), vec![Finding::Relaunched { task: TaskId(1), runs: 6 }]);
        // L'humain répond (relancer) : le compte repart.
        let d = Decision {
            id: zyvro_core::ids::DecisionId(1),
            kind: DecisionKind::Stuck,
            title: "T-1 arrêtée".into(),
            body: None,
            task: Some(TaskId(1)),
            intent: Some(IntentId(1)),
            requested_by: Actor::System,
            facts: Vec::new(),
            command: None,
            choices: Vec::new(),
            actions: Vec::new(),
            created_at: 21,
            resolution: Some(Resolution { answer: "retry/T-1".into(), label: "Relancer".into(), by: Actor::Human, at: 25, note: None }),
        };
        s.decisions.insert(d.id, d);
        assert!(relaunched(&s, &limits).is_empty());
        assert_eq!(plans_since_human(&s, IntentId(1)), 0, "pas de plan depuis la réponse");
    }

    #[test]
    fn redone_work_is_spotted_by_its_title() {
        let mut s = ProjectState::default();
        let mut merged = zyvro_core::work::Task::new_for_tests(TaskId(1), IntentId(1));
        merged.title = "Écrire le README.".into();
        merged.stage = Stage::Merged;
        s.tasks.insert(merged.id, merged);
        let mut again = zyvro_core::work::Task::new_for_tests(TaskId(2), IntentId(1));
        again.title = "écrire le readme".into();
        again.stage = Stage::Draft;
        let mut other = again.clone();
        other.id = TaskId(3);
        other.title = "Écrire le CHANGELOG".into();
        assert_eq!(redone(&s, &[&again, &other]), vec![(TaskId(2), TaskId(1))]);
    }
}
