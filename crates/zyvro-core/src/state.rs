//! L'état d'un projet, reconstruit en rejouant son journal.
//!
//! Sobre en mémoire : seul l'état courant est gardé, pas l'historique. Le
//! journal du manager ne garde en mémoire que ses dernières entrées ; le reste
//! est sur disque.

use std::collections::{BTreeMap, VecDeque};

use crate::actor::Actor;
use crate::checks::{CheckRun, Checks, RUNS_KEPT};
use crate::cost::Ledger;
use crate::decision::Decision;
use crate::event::{Event, EventKind};
use crate::ids::{DecisionId, IntentId, KnowledgeId, TaskId};
use crate::knowledge::Knowledge;
use crate::review::AgentReview;
use crate::work::{Flag, Intent, IntentStatus, Stage, Task};

/// Nombre d'entrées du journal du manager gardées en mémoire.
pub const JOURNAL_IN_MEMORY: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct JournalEntry {
    pub at: u64,
    pub actor: Actor,
    pub tool: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProjectState {
    /// Numéro du dernier événement appliqué.
    pub seq: u64,
    pub intents: BTreeMap<IntentId, Intent>,
    pub tasks: BTreeMap<TaskId, Task>,
    pub decisions: BTreeMap<DecisionId, Decision>,
    pub knowledge: Vec<Knowledge>,
    pub journal: VecDeque<JournalEntry>,
    /// Consommation des agents et limites d'abonnement observées.
    pub costs: Ledger,
    /// Relectures croisées rendues, par tâche, dans l'ordre.
    pub reviews: BTreeMap<TaskId, Vec<AgentReview>>,
    /// Les commandes de vérification : `None` tant que l'humain ne s'est pas
    /// prononcé, vides s'il n'en veut pas.
    pub checks: Option<Checks>,
    /// Derniers passages des vérifications, par tâche.
    pub check_runs: BTreeMap<TaskId, Vec<CheckRun>>,
    last_intent: u32,
    last_task: u32,
    last_decision: u32,
    last_knowledge: u32,
}

impl ProjectState {
    pub fn next_intent_id(&self) -> IntentId {
        IntentId(self.last_intent + 1)
    }

    pub fn next_task_id(&self, offset: u32) -> TaskId {
        TaskId(self.last_task + 1 + offset)
    }

    pub fn next_decision_id(&self) -> DecisionId {
        DecisionId(self.last_decision + 1)
    }

    pub fn next_knowledge_id(&self) -> KnowledgeId {
        KnowledgeId(self.last_knowledge + 1)
    }

    /// Applique un événement. Un événement incohérent (tâche inconnue…) est
    /// ignoré plutôt que de faire échouer tout le rejeu.
    pub fn apply(&mut self, event: &Event) {
        self.seq = self.seq.max(event.seq);
        match &event.kind {
            EventKind::IntentSubmitted { intent } => {
                self.last_intent = self.last_intent.max(intent.id.0);
                self.intents.insert(intent.id, intent.clone());
            }
            EventKind::IntentStatusChanged { intent, status } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.status = *status;
                }
            }
            EventKind::PlanCommitted { intent, tasks } => {
                for task in tasks {
                    self.last_task = self.last_task.max(task.id.0);
                    self.tasks.insert(task.id, task.clone());
                }
                if let Some(i) = self.intents.get_mut(intent) {
                    i.status = IntentStatus::Planned;
                    i.tasks.extend(tasks.iter().map(|t| t.id));
                }
            }
            EventKind::TaskUpdated { task, patch } => {
                if let Some(t) = self.tasks.get_mut(task) {
                    if let Some(stage) = patch.stage {
                        t.stage = stage;
                    }
                    if let Some(flag) = patch.flag {
                        t.flag = flag;
                    }
                    for (gate, state) in &patch.gates {
                        t.gates.set(*gate, *state);
                    }
                    if let Some(add) = patch.spent_add {
                        t.spent = t.spent.saturating_add(add);
                    }
                    if let Some(add) = patch.budget_add {
                        t.budget = t.budget.saturating_add(add);
                    }
                    if patch.release_agent {
                        t.agent = None;
                    }
                    if let Some(agent) = &patch.agent {
                        t.agent = Some(agent.clone());
                    }
                    if let Some(activity) = &patch.activity {
                        t.activity = Some(activity.clone());
                    }
                    t.updated_at = event.at;
                }
            }
            EventKind::DecisionRequested { decision } => {
                self.last_decision = self.last_decision.max(decision.id.0);
                self.decisions.insert(decision.id, decision.clone());
            }
            EventKind::DecisionResolved { decision, resolution } => {
                if let Some(d) = self.decisions.get_mut(decision) {
                    d.resolution = Some(resolution.clone());
                }
            }
            EventKind::KnowledgeRecorded { entry } => {
                self.last_knowledge = self.last_knowledge.max(entry.id.0);
                self.knowledge.push(entry.clone());
            }
            EventKind::RunRecorded { run } => self.costs.record(run),
            EventKind::UsageObserved { limit } => self.costs.observe(limit),
            EventKind::ReviewSubmitted { task, review } => self.reviews.entry(*task).or_default().push(review.clone()),
            EventKind::ChecksConfigured { checks } => self.checks = Some(checks.clone()),
            EventKind::ChecksRan { task, run } => {
                let runs = self.check_runs.entry(*task).or_default();
                runs.push(run.clone());
                if runs.len() > RUNS_KEPT {
                    runs.remove(0);
                }
            }
        }

        if event.actor == Actor::Manager || matches!(event.kind, EventKind::IntentSubmitted { .. }) {
            self.journal.push_back(JournalEntry {
                at: event.at,
                actor: event.actor.clone(),
                tool: event.tool.clone(),
                text: event.kind.summary(),
            });
            while self.journal.len() > JOURNAL_IN_MEMORY {
                self.journal.pop_front();
            }
        }
    }

    pub fn open_decisions(&self) -> impl Iterator<Item = &Decision> {
        self.decisions.values().filter(|d| d.is_open())
    }

    pub fn waiting_count(&self) -> u32 {
        self.open_decisions().count() as u32
    }

    /// Intentions qui attendent d'être découpées.
    pub fn open_intents(&self) -> impl Iterator<Item = &Intent> {
        self.intents.values().filter(|i| i.status == IntentStatus::Open)
    }

    /// L'exception à montrer pour une tâche : la sienne, sinon « bloquée » si
    /// une dépendance n'est pas encore approuvée.
    pub fn effective_flag(&self, task: &Task) -> Option<Flag> {
        if self.open_decisions().any(|d| d.task == Some(task.id)) {
            return Some(Flag::Waiting);
        }
        task.flag.or_else(|| {
            let blocked = task.stage < Stage::Running
                && task
                    .depends_on
                    .iter()
                    .any(|dep| self.tasks.get(dep).is_none_or(|d| !d.stage.satisfies_dependents()));
            blocked.then_some(Flag::Blocked)
        })
    }

    /// Sessions d'agents qui portent une tâche en cours.
    pub fn active_agents(&self) -> u32 {
        let mut agents: Vec<&str> = self
            .tasks
            .values()
            .filter(|t| matches!(t.stage, Stage::Running | Stage::Verifying))
            .filter_map(|t| t.agent.as_deref())
            .collect();
        agents.sort_unstable();
        agents.dedup();
        agents.len() as u32
    }

    pub fn tasks_in(&self, stage: Stage) -> impl Iterator<Item = &Task> {
        self.tasks.values().filter(move |t| t.stage == stage)
    }
}
