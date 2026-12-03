//! Le journal : tout ce qui arrive dans un projet est un événement, ajouté à
//! la fin et jamais réécrit. L'état se reconstruit en les rejouant.

use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::checks::{CheckRun, Checks, MainCheck};
use crate::cost::{Run, UsageLimit, format_tokens};
use crate::decision::{Decision, Resolution};
use crate::ids::{DecisionId, IntentId, KnowledgeId, MilestoneId, TaskId};
use crate::knowledge::{Knowledge, ProjectMap, Retirement};
use crate::review::AgentReview;
use crate::policy::Policy;
use crate::remote::Publication;
use crate::roadmap::{CriterionCheck, Horizon, Milestone, MilestoneStatus};
use crate::work::{Flag, GateKind, GateState, Intent, IntentStatus, Message, Stage, Task};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Numéro d'ordre dans le journal, à partir de 1.
    pub seq: u64,
    /// Horodatage, en millisecondes depuis l'epoch Unix.
    pub at: u64,
    pub actor: Actor,
    /// Outil qui a produit l'événement (`zyvro_plan_commit`…).
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    IntentSubmitted { intent: Intent },
    IntentStatusChanged { intent: IntentId, status: IntentStatus },
    /// Un plan du manager. Proposé, ses tâches attendent que l'humain le
    /// lance ; il remplace alors les tâches proposées qui n'ont pas été lancées.
    PlanCommitted {
        intent: IntentId,
        tasks: Vec<Task>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        proposed: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        replaces: Vec<TaskId>,
    },
    /// Un message dans le fil d'une intention.
    IntentMessage { intent: IntentId, message: Message },
    /// Le manager a reçu le fil jusqu'à ce message (exclu).
    IntentRead { intent: IntentId, upto: usize },
    /// L'intention reçoit un nom court ; l'acteur de l'événement l'a nommée.
    IntentRenamed { intent: IntentId, name: String },
    /// Le plafond d'une intention, en % de la semaine Claude (0 : sans plafond) ;
    /// un plafond atteint est levé.
    IntentBudgetSet { intent: IntentId, cap: u8 },
    /// L'intention a atteint son plafond (constaté par Atlas Editor) : plus rien ne
    /// part pour elle tant que l'humain ne le relève pas.
    IntentBudgetReached { intent: IntentId, percent: f64 },
    /// Le pilote automatique part : il mène les jalons de « Maintenant » sans
    /// dépasser `budget` % de la semaine Claude, jusqu'à `until` s'il y en a une.
    AutopilotStarted {
        budget: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<u64>,
    },
    /// Le pilote automatique s'arrête, et pourquoi.
    AutopilotStopped { reason: String },
    /// Les réglages du projet, réécrits en entier.
    PolicyChanged { policy: Policy },
    /// Ce qu'Atlas Editor a fait seul et que l'humain doit pouvoir retrouver.
    Notice { text: String },
    TaskUpdated { task: TaskId, patch: TaskPatch },
    DecisionRequested { decision: Decision },
    DecisionResolved { decision: DecisionId, resolution: Resolution },
    KnowledgeRecorded { entry: Knowledge },
    /// Une entrée du savoir corrigée ; les champs absents ne changent pas.
    KnowledgeRevised {
        id: KnowledgeId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tags: Option<Vec<String>>,
        note: String,
    },
    /// Une entrée du savoir retirée : fausse ou devenue inutile.
    KnowledgeRetired { id: KnowledgeId, retirement: Retirement },
    /// Un lancement d'agent terminé et ce qu'il a consommé (constaté par Atlas Editor).
    RunRecorded { run: Run },
    /// Une limite d'abonnement, telle qu'une CLI l'a rapportée.
    UsageObserved { limit: UsageLimit },
    /// La relecture croisée d'une tâche, rendue par un agent.
    ReviewSubmitted { task: TaskId, review: AgentReview },
    /// Les commandes de vérification du projet, acceptées par l'humain.
    ChecksConfigured { checks: Checks },
    /// Un passage des vérifications sur la branche d'une tâche (constaté par Atlas Editor).
    ChecksRan { task: TaskId, run: CheckRun },
    /// La vérification de la branche principale après une fusion (constatée par Atlas Editor).
    MainChecked { check: MainCheck },
    /// Un push d'Atlas Editor vers le dépôt distant pour une intention, et la CI qui a suivi.
    Published { publication: Publication },
    /// La carte du projet, réécrite en entier.
    ProjectMapUpdated { map: ProjectMap },
    /// Une étape ajoutée à la feuille de route (proposée, si c'est le manager).
    MilestoneAdded { milestone: Milestone },
    /// Une étape réécrite ; les champs absents ne changent pas.
    MilestoneRevised {
        id: MilestoneId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        /// Les critères réécrits ; un critère inchangé garde son état.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        criteria: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depends_on: Option<Vec<MilestoneId>>,
        note: String,
    },
    /// Des critères constatés atteints ou non (au bilan d'une intention).
    MilestoneChecked {
        id: MilestoneId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<IntentId>,
        checks: Vec<CriterionCheck>,
    },
    /// Une étape déplacée dans `horizon`, juste après `after` (en tête sans lui).
    MilestoneMoved {
        id: MilestoneId,
        horizon: Horizon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<MilestoneId>,
    },
    /// Ce qu'une intention a fait avancer.
    MilestoneProgress {
        id: MilestoneId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<IntentId>,
        text: String,
    },
    /// Gardée, atteinte, écartée ou rouverte.
    MilestoneStatusChanged {
        id: MilestoneId,
        status: MilestoneStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Une intention rattachée à une étape, ou détachée (`None`).
    IntentLinked {
        intent: IntentId,
        #[serde(default)]
        milestone: Option<MilestoneId>,
    },
}

/// Ce qui change sur une tâche ; les champs absents ne changent pas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// `Some(None)` efface l'exception ; écrit `null` dans le journal, qui doit
    /// se relire comme « présent et vide », pas comme « absent ».
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub flag: Option<Option<Flag>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<(GateKind, GateState)>,
    /// Consommation ajoutée, dans l'unité de la voie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent_add: Option<u64>,
    /// Budget ajouté, dans l'unité de la voie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_add: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// La session est détachée : la tâche peut être reprise par une autre.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Le compte rendu complet de la session (son dernier message), relevé par Atlas Editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// La tâche est close sans fusion, pour cette raison.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    /// Nouveau modèle pour sa session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::models::ModelTier>,
    /// Nouvel effort pour sa session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::models::Effort>,
    /// Pourquoi ce choix (« choisi par l'humain »).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice_why: Option<String>,
}

/// Un champ présent dans le JSON, même `null`, donne `Some(…)`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

impl EventKind {
    /// Une phrase pour le journal du manager.
    pub fn summary(&self) -> String {
        match self {
            EventKind::IntentSubmitted { intent } => format!("Nouvelle intention {} : « {} »", intent.id, intent.text),
            EventKind::IntentStatusChanged { intent, status } => format!("{intent} : {}", status.label()),
            EventKind::PlanCommitted { intent, tasks, proposed, .. } => {
                let deps: usize = tasks.iter().map(|t| t.depends_on.len()).sum();
                let verb = if *proposed { "Plan proposé pour" } else { "Découpage de" };
                format!("{verb} {intent} : {} tâches et {deps} dépendances.", tasks.len())
            }
            EventKind::IntentMessage { intent, message } => {
                let text: String = message.text.chars().take(120).collect();
                format!("{} dans {intent} : {text}", message.from.label())
            }
            EventKind::IntentRead { intent, upto } => format!("Le manager lit {intent} ({upto} messages)"),
            EventKind::IntentRenamed { intent, name } => format!("{intent} s’appelle « {name} »"),
            EventKind::PolicyChanged { policy } => format!(
                "Réglages : manager {}, relecture {}, sessions jusqu’à {} effort {}, fusion {}, pause à {} %, plafond des intentions {}, {} commandes autorisées",
                policy.manager.label(),
                policy.reviewer.label(),
                policy.max_model.label(),
                policy.max_effort.label(),
                if policy.auto_merge { "automatique" } else { "approuvée par l’humain" },
                policy.pause_at,
                crate::budget::cap_label(policy.intent_cap),
                policy.allowed_commands.len()
            ),
            EventKind::IntentBudgetSet { intent, cap } => format!("{intent} : plafond {}", crate::budget::cap_label(*cap)),
            EventKind::IntentBudgetReached { intent, percent } => {
                format!("{intent} a atteint son plafond : {} de la semaine Claude", crate::quota::format_percent(*percent))
            }
            EventKind::AutopilotStarted { budget, until } => match until {
                Some(_) => format!("Pilote automatique lancé : {budget} % de la semaine Claude au plus, avec une heure d’arrêt"),
                None => format!("Pilote automatique lancé : {budget} % de la semaine Claude au plus"),
            },
            EventKind::AutopilotStopped { reason } => format!("Pilote automatique arrêté : {reason}"),
            EventKind::Notice { text } => text.clone(),
            EventKind::TaskUpdated { task, patch } => {
                let mut parts = Vec::new();
                if let Some(stage) = patch.stage {
                    parts.push(format!("passe en « {} »", stage.label()));
                }
                if let Some(flag) = patch.flag {
                    parts.push(match flag {
                        Some(f) => format!("signale « {} »", f.label()),
                        None => "lève son exception".to_owned(),
                    });
                }
                if let Some(activity) = &patch.activity {
                    parts.push(activity.clone());
                }
                if patch.model.is_some() || patch.effort.is_some() {
                    let what: Vec<&str> = patch.model.map(|m| m.label()).into_iter().chain(patch.effort.map(|e| e.label())).collect();
                    parts.push(format!("prendra {}", what.join(", effort ")));
                }
                if parts.is_empty() {
                    format!("{task} mise à jour")
                } else {
                    format!("{task} {}", parts.join(", "))
                }
            }
            EventKind::DecisionRequested { decision } => format!("Demande {} : {}", decision.id, decision.title),
            EventKind::DecisionResolved { decision, resolution } => {
                format!("{decision} : « {} » ({})", resolution.label, resolution.by.label())
            }
            EventKind::KnowledgeRecorded { entry } => format!("Savoir {} : {}", entry.id, entry.title),
            EventKind::KnowledgeRevised { id, note, .. } => format!("Savoir {id} corrigé : {note}"),
            EventKind::KnowledgeRetired { id, retirement } => format!("Savoir {id} retiré : {}", retirement.reason),
            EventKind::RunRecorded { run } => format!(
                "{} : {} jetons hors cache",
                run.agent,
                format_tokens(run.tokens.billable())
            ),
            EventKind::UsageObserved { limit } => {
                format!("{} · {} : {} %", limit.provider.label(), limit.window_label(), limit.percent)
            }
            EventKind::ChecksConfigured { checks } => {
                let mut list: Vec<&str> = checks.commands().into_iter().map(|(_, c)| c).collect();
                list.extend(checks.after_merge.as_deref());
                if list.is_empty() {
                    "Pas de vérifications du projet".to_owned()
                } else {
                    format!("Vérifications du projet : {}", list.join(", "))
                }
            }
            EventKind::ChecksRan { task, run } => format!("Vérifications de {task} : {}", run.summary()),
            EventKind::MainChecked { check } => format!("{} après la fusion de {} : {}", check.into, check.task, check.run.summary()),
            EventKind::Published { publication } => format!("{} · {}", publication.intent, publication.summary()),
            EventKind::ProjectMapUpdated { map } => match &map.note {
                Some(note) => format!("Carte du projet, version {} : {note}", map.version),
                None => format!("Carte du projet, version {}", map.version),
            },
            EventKind::ReviewSubmitted { task, review } => {
                format!("Relecture de {task} par {} : {}", review.by, review.verdict.label().to_lowercase())
            }
            EventKind::MilestoneAdded { milestone } => {
                let verb = if milestone.status == MilestoneStatus::Proposed { "proposé" } else { "ajouté" };
                format!("Feuille de route : {} « {} » {verb} ({})", milestone.id, milestone.title, milestone.horizon.label())
            }
            EventKind::MilestoneRevised { id, note, .. } => format!("Feuille de route : {id} réécrit : {note}"),
            EventKind::MilestoneChecked { id, checks, .. } => {
                let met = checks.iter().filter(|c| c.met).count();
                format!("Feuille de route : {id}, {met} critère(s) sur {} constaté(s) atteint(s)", checks.len())
            }
            EventKind::MilestoneMoved { id, horizon, .. } => format!("Feuille de route : {id} passe en « {} »", horizon.label()),
            EventKind::MilestoneProgress { id, text, .. } => format!("Feuille de route : {id} avance : {text}"),
            EventKind::MilestoneStatusChanged { id, status, reason } => match reason {
                Some(why) => format!("Feuille de route : {id} {} : {why}", status.label()),
                None => format!("Feuille de route : {id} {}", status.label()),
            },
            EventKind::IntentLinked { intent, milestone } => match milestone {
                Some(m) => format!("{intent} rattachée à {m}"),
                None => format!("{intent} détachée de la feuille de route"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_a_flag_survives_the_journal() {
        let cleared = TaskPatch { flag: Some(None), ..Default::default() };
        let json = serde_json::to_string(&cleared).unwrap();
        assert_eq!(json, r#"{"flag":null}"#);
        assert_eq!(serde_json::from_str::<TaskPatch>(&json).unwrap(), cleared);

        let untouched: TaskPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(untouched.flag, None);

        let set = TaskPatch { flag: Some(Some(Flag::Failed)), release_agent: true, ..Default::default() };
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(serde_json::from_str::<TaskPatch>(&json).unwrap(), set);
    }
}
