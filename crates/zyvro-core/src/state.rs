//! L'état d'un projet, reconstruit en rejouant son journal.
//!
//! Sobre en mémoire, même au bout d'années : seul le travail vivant est
//! gardé. Une tâche fusionnée depuis une semaine, ses décisions closes, ses
//! relectures et ses vérifications quittent la mémoire ([`ProjectState::archive`]) ;
//! elles restent dans le journal sur disque. Le savoir du projet, lui, reste.

use std::collections::{BTreeMap, HashSet, VecDeque};

use crate::actor::Actor;
use crate::checks::{CheckRun, Checks, MainCheck, RUNS_KEPT};
use crate::cost::Ledger;
use crate::decision::Decision;
use crate::event::{Event, EventKind};
use crate::history::{CHAPTERS_KEPT, Chapter, ChapterTask};
use crate::ids::{DecisionId, IntentId, KnowledgeId, MilestoneId, TaskId};
use crate::knowledge::{Knowledge, ProjectMap};
use crate::policy::Policy;
use crate::remote::Publication;
use crate::review::AgentReview;
use crate::roadmap::{self as rm, Closing, Criterion, Milestone, MilestoneStatus, PROGRESS_KEPT, Progress};
use crate::decision::DecisionKind;
use crate::work::{Flag, Intent, IntentStatus, Message, Stage, Task};

/// Nombre d'entrées du journal du manager gardées en mémoire.
pub const JOURNAL_IN_MEMORY: usize = 200;
const DAY_MS: u64 = 86_400_000;
/// Le travail terminé depuis plus longtemps quitte la mémoire.
pub const ARCHIVE_AFTER_MS: u64 = 7 * DAY_MS;
/// Une réponse à une question de quota vaut pour toute la fenêtre de limite
/// (jusqu'à 30 jours) : elle reste plus longtemps.
const QUOTA_KEPT_MS: u64 = 45 * DAY_MS;

/// Ce qu'Atlas Editor a fait seul, gardé pour le fil « Atelier ».
pub const NOTICES_KEPT: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub at: u64,
    pub text: String,
}

/// Ce qui a quitté la mémoire (et reste dans le journal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Archived {
    pub intents: u64,
    pub tasks: u64,
    pub decisions: u64,
}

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
    /// La dernière vérification de la branche principale après une fusion.
    pub main_check: Option<MainCheck>,
    /// Le dernier push d'Atlas Editor pour chaque intention, avec sa CI.
    pub publications: BTreeMap<IntentId, Publication>,
    pub archived: Archived,
    /// Ce qui reste des intentions et des tâches archivées : l'histoire du projet.
    pub chapters: BTreeMap<IntentId, Chapter>,
    /// La carte du projet, si un agent l'a écrite.
    pub project_map: Option<ProjectMap>,
    /// Ce qu'Atlas Editor fait seul, et jusqu'où.
    pub policy: Policy,
    /// Ce qu'Atlas Editor a fait seul, les plus récents à la fin.
    pub notices: VecDeque<Notice>,
    /// Le pilote automatique, quand il tourne.
    pub autopilot: Option<crate::autopilot::Autopilot>,
    /// La feuille de route, dans l'ordre d'affichage (Maintenant, Ensuite,
    /// Plus tard). Elle ne quitte jamais la mémoire.
    pub roadmap: Vec<Milestone>,
    last_intent: u32,
    last_task: u32,
    last_decision: u32,
    last_knowledge: u32,
    last_milestone: u32,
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

    pub fn next_milestone_id(&self) -> MilestoneId {
        MilestoneId(self.last_milestone + 1)
    }

    pub fn milestone(&self, id: MilestoneId) -> Option<&Milestone> {
        self.roadmap.iter().find(|m| m.id == id)
    }

    fn milestone_mut(&mut self, id: MilestoneId) -> Option<&mut Milestone> {
        self.roadmap.iter_mut().find(|m| m.id == id)
    }

    /// Applique un événement. Un événement incohérent (tâche inconnue…) est
    /// ignoré plutôt que de faire échouer tout le rejeu.
    pub fn apply(&mut self, event: &Event) {
        self.seq = self.seq.max(event.seq);
        match &event.kind {
            EventKind::IntentSubmitted { intent } => {
                self.last_intent = self.last_intent.max(intent.id.0);
                let mut intent = intent.clone();
                // Les journaux d'avant le fil : l'intention en est le premier message.
                if intent.messages.is_empty() {
                    intent.messages.push(Message { from: intent.author.clone(), text: intent.text.clone(), at: intent.created_at });
                }
                if let Some(id) = intent.milestone
                    && let Some(m) = self.milestone_mut(id)
                    && !m.intents.contains(&intent.id)
                {
                    m.intents.push(intent.id);
                }
                self.intents.insert(intent.id, intent);
            }
            EventKind::IntentMessage { intent, message } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.messages.push(message.clone());
                }
            }
            EventKind::IntentRead { intent, upto } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.manager_read = (*upto).min(i.messages.len());
                }
            }
            EventKind::IntentRenamed { intent, name } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.name = Some(name.clone());
                    i.named_by = Some(event.actor.clone());
                }
            }
            EventKind::IntentBudgetSet { intent, cap } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.budget = Some(crate::budget::IntentBudget { cap: *cap, reached_at: None });
                }
            }
            EventKind::IntentBudgetReached { intent, .. } => {
                if let Some(b) = self.intents.get_mut(intent).and_then(|i| i.budget.as_mut()) {
                    b.reached_at = Some(event.at);
                }
            }
            EventKind::AutopilotStarted { budget, until } => {
                self.autopilot = Some(crate::autopilot::Autopilot {
                    budget: *budget,
                    started_at: event.at,
                    until: *until,
                    claude_units_at_start: self.costs.total.claude_units,
                    codex_units_at_start: self.costs.total.codex_units,
                });
            }
            EventKind::AutopilotStopped { .. } => self.autopilot = None,
            EventKind::PolicyChanged { policy } => self.policy = policy.clone(),
            EventKind::Notice { text } => {
                self.notices.push_back(Notice { at: event.at, text: text.clone() });
                while self.notices.len() > NOTICES_KEPT {
                    self.notices.pop_front();
                }
            }
            EventKind::IntentStatusChanged { intent, status } => {
                if let Some(i) = self.intents.get_mut(intent) {
                    i.status = *status;
                    // Livrée (puis validée), ou abandonnée : c'est là qu'elle prend place
                    // dans l'histoire. Validée garde le moment de la livraison.
                    match status {
                        IntentStatus::Delivered | IntentStatus::Dropped => i.finished_at = Some(event.at),
                        IntentStatus::Done => i.finished_at = i.finished_at.or(Some(event.at)),
                        _ => i.finished_at = None,
                    }
                }
            }
            EventKind::PlanCommitted { intent, tasks, proposed, replaces } => {
                // Seules des tâches pas encore commencées peuvent être remplacées.
                let replaced: Vec<TaskId> = replaces.iter().copied().filter(|id| self.tasks.get(id).is_some_and(Task::untouched)).collect();
                for id in &replaced {
                    self.tasks.remove(id);
                }
                for task in tasks {
                    self.last_task = self.last_task.max(task.id.0);
                    self.tasks.insert(task.id, task.clone());
                }
                if let Some(i) = self.intents.get_mut(intent) {
                    i.tasks.retain(|t| !replaced.contains(t));
                    i.tasks.extend(tasks.iter().map(|t| t.id));
                    // Un plan d'avant le fil a répondu à tout ce qui précédait.
                    if !*proposed {
                        i.manager_read = i.messages.len();
                    }
                    i.status = match (*proposed, i.status) {
                        (true, IntentStatus::Open | IntentStatus::Proposed) => IntentStatus::Proposed,
                        _ => IntentStatus::Planned,
                    };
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
                        // Passer en revue, c'est rendre compte : ce résumé reste. Celui
                        // de la session (ou de l'humain), pas celui du relecteur.
                        let reports = match &event.actor {
                            Actor::Agent(name) => !name.starts_with("relecture-"),
                            Actor::Human => true,
                            _ => false,
                        };
                        if patch.stage == Some(Stage::Review) && reports {
                            t.summary = Some(activity.clone());
                        }
                    }
                    if let Some(report) = &patch.report {
                        t.report = Some(report.clone());
                    }
                    if let Some(model) = patch.model {
                        t.model = Some(model);
                    }
                    if let Some(effort) = patch.effort {
                        t.effort = Some(effort);
                    }
                    if let Some(why) = &patch.choice_why {
                        t.choice_why = Some(why.clone());
                    }
                    if let Some(why) = &patch.closed {
                        t.closed = Some(why.clone());
                        t.flag = None;
                        t.agent = None;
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
            EventKind::KnowledgeRevised { id, title, body, tags, note } => {
                if let Some(k) = self.knowledge.iter_mut().find(|k| k.id == *id) {
                    if let Some(title) = title {
                        k.title = title.clone();
                    }
                    if let Some(body) = body {
                        k.body = body.clone();
                    }
                    if let Some(tags) = tags {
                        k.tags = tags.clone();
                    }
                    k.revisions += 1;
                    k.revised = Some((event.actor.clone(), event.at, note.clone()));
                }
            }
            EventKind::KnowledgeRetired { id, retirement } => {
                if let Some(k) = self.knowledge.iter_mut().find(|k| k.id == *id) {
                    k.retired = Some(retirement.clone());
                }
            }
            EventKind::RunRecorded { run } => self.costs.record(run),
            EventKind::UsageObserved { limit } => self.costs.observe(limit),
            EventKind::ReviewSubmitted { task, review } => self.reviews.entry(*task).or_default().push(review.clone()),
            EventKind::ChecksConfigured { checks } => self.checks = Some(checks.clone()),
            EventKind::MainChecked { check } => self.main_check = Some(check.clone()),
            EventKind::Published { publication } => {
                self.publications.insert(publication.intent, publication.clone());
            }
            EventKind::ProjectMapUpdated { map } => self.project_map = Some(map.clone()),
            EventKind::MilestoneAdded { milestone } => {
                self.last_milestone = self.last_milestone.max(milestone.id.0);
                rm::push(&mut self.roadmap, milestone.clone());
            }
            EventKind::MilestoneRevised { id, title, goal, scope, criteria, depends_on, .. } => {
                if let Some(m) = self.milestone_mut(*id) {
                    if let Some(title) = title {
                        m.title = title.clone();
                    }
                    if let Some(goal) = goal {
                        m.goal = goal.clone();
                    }
                    if let Some(scope) = scope {
                        m.scope = scope.clone();
                    }
                    if let Some(texts) = criteria {
                        // Un critère dont le texte n'a pas changé garde son état.
                        let old = std::mem::take(&mut m.criteria);
                        m.criteria = texts
                            .iter()
                            .map(|t| old.iter().find(|c| c.text == *t).cloned().unwrap_or_else(|| Criterion::new(t.clone())))
                            .collect();
                    }
                    if let Some(deps) = depends_on {
                        m.depends_on = deps.clone();
                    }
                    m.revisions += 1;
                }
            }
            EventKind::MilestoneChecked { id, checks, .. } => {
                if let Some(m) = self.milestone_mut(*id) {
                    for check in checks {
                        if let Some(c) = (check.criterion as usize).checked_sub(1).and_then(|i| m.criteria.get_mut(i)) {
                            c.met = check.met;
                            c.evidence = Some(check.evidence.clone()).filter(|e| !e.is_empty());
                        }
                    }
                }
            }
            EventKind::MilestoneMoved { id, horizon, after } => rm::move_to(&mut self.roadmap, *id, *horizon, *after),
            EventKind::MilestoneProgress { id, intent, text } => {
                if let Some(m) = self.milestone_mut(*id) {
                    m.progress.push(Progress { intent: *intent, text: text.clone(), by: event.actor.clone(), at: event.at });
                    if m.progress.len() > PROGRESS_KEPT {
                        m.progress.remove(0);
                    }
                }
            }
            EventKind::MilestoneStatusChanged { id, status, reason } => {
                if let Some(m) = self.milestone_mut(*id) {
                    m.status = *status;
                    m.closed = match status {
                        MilestoneStatus::Reached | MilestoneStatus::Dropped => {
                            Some(Closing { by: event.actor.clone(), at: event.at, reason: reason.clone().unwrap_or_default() })
                        }
                        _ => None,
                    };
                }
            }
            EventKind::IntentLinked { intent, milestone } => {
                let old = self.intents.get(intent).and_then(|i| i.milestone);
                if let Some(old) = old.filter(|o| Some(*o) != *milestone)
                    && let Some(m) = self.milestone_mut(old)
                {
                    m.intents.retain(|i| i != intent);
                }
                if let Some(id) = milestone
                    && let Some(m) = self.milestone_mut(*id)
                    && !m.intents.contains(intent)
                {
                    m.intents.push(*intent);
                }
                if let Some(i) = self.intents.get_mut(intent) {
                    i.milestone = *milestone;
                }
            }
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

    /// Où en est une étape de la feuille de route.
    pub fn milestone_phase(&self, m: &Milestone) -> rm::Phase {
        match m.status {
            MilestoneStatus::Proposed => return rm::Phase::Proposed,
            MilestoneStatus::Reached => return rm::Phase::Reached,
            MilestoneStatus::Dropped => return rm::Phase::Dropped,
            MilestoneStatus::Active => {}
        }
        let live = m.intents.iter().rev().filter_map(|id| self.intents.get(id));
        let mut delivered = None;
        for i in live {
            match i.status {
                IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned => return rm::Phase::Running(i.id),
                IntentStatus::Delivered => delivered = delivered.or(Some(i.id)),
                IntentStatus::Done | IntentStatus::Dropped => {}
            }
        }
        if let Some(id) = delivered {
            return rm::Phase::Delivered(id);
        }
        if let Some(first) = rm::unmet_deps(&self.roadmap, m).first() {
            return rm::Phase::Blocked(*first);
        }
        if m.intents.is_empty() { rm::Phase::NotStarted } else { rm::Phase::Resume }
    }

    /// Tâches fusionnées (ou closes) et tâches en tout, sur les intentions qui
    /// servent une étape, archivées comprises.
    pub fn milestone_tally(&self, m: &Milestone) -> (usize, usize) {
        let (mut done, mut total) = (0, 0);
        for id in &m.intents {
            for t in self.tasks.values().filter(|t| t.intent == *id && t.stage != Stage::Draft) {
                total += 1;
                if t.stage == Stage::Merged || t.closed.is_some() {
                    done += 1;
                }
            }
            if let Some(c) = self.chapters.get(id) {
                total += c.tasks.len();
                done += c.tasks.iter().filter(|t| t.merged).count();
            }
        }
        (done, total)
    }

    /// Une tâche qui a existé dans ce projet, en mémoire ou archivée.
    pub fn task_known(&self, id: TaskId) -> bool {
        self.tasks.contains_key(&id) || (1..=self.last_task).contains(&id.0)
    }

    /// Une dépendance satisfaite : approuvée, fusionnée, ou archivée (seul le
    /// travail fusionné est archivé).
    pub fn task_done(&self, id: TaskId) -> bool {
        match self.tasks.get(&id) {
            Some(t) => t.stage.satisfies_dependents() || t.closed.is_some(),
            None => self.task_known(id),
        }
    }

    /// Fait quitter la mémoire au travail terminé depuis plus d'une semaine à
    /// `now` : tâches fusionnées (ou d'intentions abandonnées) sans décision
    /// ouverte, leurs décisions closes, relectures et vérifications ; puis les
    /// intentions closes dont plus aucune tâche n'est en mémoire. Le journal
    /// garde tout. Renvoie vrai si quelque chose a été archivé.
    pub fn archive(&mut self, now: u64) -> bool {
        let old = |at: u64| at.saturating_add(ARCHIVE_AFTER_MS) <= now;
        let dropped: HashSet<IntentId> =
            self.intents.values().filter(|i| i.status == IntentStatus::Dropped).map(|i| i.id).collect();
        let waiting: HashSet<TaskId> = self.open_decisions().filter_map(|d| d.task).collect();
        let tasks: Vec<TaskId> = self
            .tasks
            .values()
            .filter(|t| old(t.updated_at) && !waiting.contains(&t.id))
            .filter(|t| {
                t.done()
                    || (dropped.contains(&t.intent) && !matches!(t.stage, Stage::Running | Stage::Verifying))
            })
            .map(|t| t.id)
            .collect();
        for id in &tasks {
            // Ce qu'elle a fait reste dans l'histoire, au chapitre de son intention.
            if let Some(task) = self.tasks.get(id) {
                let chapter = self.chapters.entry(task.intent).or_default();
                chapter.tasks.push(ChapterTask::of(task));
            }
            self.tasks.remove(id);
            self.reviews.remove(id);
            self.check_runs.remove(id);
            self.costs.tasks.remove(id);
        }
        let before = self.decisions.len();
        let live = &self.tasks;
        self.decisions.retain(|_, d| {
            let Some(r) = &d.resolution else { return true };
            let kept = if d.kind == DecisionKind::Quota { QUOTA_KEPT_MS } else { ARCHIVE_AFTER_MS };
            let recent = r.at.saturating_add(kept) > now;
            recent || d.task.is_some_and(|t| live.contains_key(&t))
        });
        let decisions = (before - self.decisions.len()) as u64;
        let intents: Vec<IntentId> = self
            .intents
            .values()
            .filter(|i| matches!(i.status, IntentStatus::Done | IntentStatus::Dropped) && old(i.created_at))
            .filter(|i| i.tasks.iter().all(|t| !self.tasks.contains_key(t)))
            .map(|i| i.id)
            .collect();
        for id in &intents {
            let Some(intent) = self.intents.remove(id) else { continue };
            let chapter = self.chapters.entry(*id).or_default();
            chapter.title = intent.title();
            chapter.status = Some(intent.status);
            chapter.created_at = intent.created_at;
            chapter.finished_at = intent.finished_at;
            chapter.closed = true;
            chapter.tasks.sort_by_key(|t| t.id);
            if let Some(totals) = self.costs.intents.remove(id) {
                chapter.totals.merge(&totals);
            }
        }
        // Bornée, même au bout d'années : les plus anciens chapitres clos ne
        // restent que dans le journal.
        let closed = self.chapters.values().filter(|c| c.closed).count();
        if closed > CHAPTERS_KEPT {
            let oldest: Vec<IntentId> = self.chapters.iter().filter(|(_, c)| c.closed).map(|(id, _)| *id).take(closed - CHAPTERS_KEPT).collect();
            for id in oldest {
                self.chapters.remove(&id);
            }
        }
        self.archived.tasks += tasks.len() as u64;
        self.archived.decisions += decisions;
        self.archived.intents += intents.len() as u64;
        !(tasks.is_empty() && decisions == 0 && intents.is_empty())
    }

    /// L'intention d'une décision : la sienne, sinon celle de sa tâche.
    pub fn intent_of(&self, decision: &Decision) -> Option<IntentId> {
        decision.intent.or_else(|| decision.task.and_then(|t| self.tasks.get(&t)).map(|t| t.intent))
    }

    pub fn open_decisions(&self) -> impl Iterator<Item = &Decision> {
        self.decisions.values().filter(|d| d.is_open())
    }

    pub fn waiting_count(&self) -> u32 {
        self.open_decisions().count() as u32
    }

    /// Une tâche commencée et pas encore fusionnée : sa branche vit, et ce
    /// qu'elle modifie entrera en conflit avec une autre qui touche les mêmes chemins.
    pub fn in_flight(&self, task: &Task) -> bool {
        !task.untouched()
            && !task.done()
            && self.intents.get(&task.intent).is_none_or(|i| i.status != IntentStatus::Dropped)
    }

    /// La tâche en cours qui modifie les mêmes chemins que `task`, et lequel :
    /// `task` l'attend pour commencer.
    pub fn overlap_blocker(&self, task: &Task) -> Option<(TaskId, String)> {
        self.tasks
            .values()
            .filter(|other| other.id != task.id && self.in_flight(other))
            .find_map(|other| task.overlap_with(other).map(|path| (other.id, path.to_owned())))
    }

    /// Les tâches proposées d'une intention, pas encore lancées.
    pub fn proposed_tasks(&self, intent: crate::ids::IntentId) -> Vec<&Task> {
        // Une tâche retirée du plan (close) avant son lancement n'en fait plus partie.
        self.tasks.values().filter(|t| t.intent == intent && t.stage == Stage::Draft && t.closed.is_none()).collect()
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
                    .any(|dep| !self.task_done(*dep));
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
