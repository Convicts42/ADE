//! Le travail : une intention, découpée en tâches par l'agent chef.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{IntentId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    /// Attend la réponse du manager : discussion, puis plan.
    Open,
    /// Un plan est proposé : l'humain le lance ou en discute.
    Proposed,
    /// Lancée : les sessions y travaillent.
    Planned,
    /// Tout est fusionné : l'humain valide le résultat ou demande une suite.
    Delivered,
    Done,
    Dropped,
}

/// Un message du fil d'une intention : l'humain et le manager y discutent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub from: Actor,
    pub text: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    pub id: IntentId,
    pub text: String,
    pub author: Actor,
    pub status: IntentStatus,
    pub created_at: u64,
    #[serde(default)]
    pub tasks: Vec<TaskId>,
    /// Le fil : le premier message est l'intention elle-même.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// Messages du fil déjà remis au manager.
    #[serde(default)]
    pub manager_read: usize,
    /// Quand elle a été livrée, ou abandonnée : sa place dans l'histoire du projet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
}

impl Intent {
    /// L'humain a écrit dans le fil depuis la dernière lecture du manager.
    pub fn awaits_manager(&self) -> bool {
        self.status != IntentStatus::Dropped && self.messages.iter().skip(self.manager_read).any(|m| m.from == Actor::Human)
    }

    /// Un titre court pour les listes : la première ligne de l'intention.
    pub fn title(&self) -> String {
        let line = self.text.lines().next().unwrap_or("").trim();
        if line.chars().count() > 80 { line.chars().take(79).collect::<String>() + "…" } else { line.to_owned() }
    }

    /// Où reprend le fil après la dernière réponse du manager.
    pub fn after_last_reply(&self) -> usize {
        self.messages.iter().rposition(|m| m.from == Actor::Manager).map_or(0, |i| i + 1)
    }
}

impl IntentStatus {
    pub fn label(self) -> &'static str {
        match self {
            IntentStatus::Open => "en discussion",
            IntentStatus::Proposed => "plan proposé",
            IntentStatus::Planned => "en cours",
            IntentStatus::Delivered => "livrée",
            IntentStatus::Done => "terminée",
            IntentStatus::Dropped => "abandonnée",
        }
    }

    /// L'intention est close : validée ou abandonnée.
    pub fn is_closed(self) -> bool {
        matches!(self, IntentStatus::Done | IntentStatus::Dropped)
    }
}

/// La colonne d'une tâche sur le tableau, dans l'ordre du cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Draft,
    Ready,
    Running,
    Verifying,
    Review,
    Approved,
    Merged,
}

impl Stage {
    pub const ALL: [Stage; 7] = [
        Stage::Draft,
        Stage::Ready,
        Stage::Running,
        Stage::Verifying,
        Stage::Review,
        Stage::Approved,
        Stage::Merged,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Draft => "Proposée",
            Stage::Ready => "Prête",
            Stage::Running => "En cours",
            Stage::Verifying => "Vérifie",
            Stage::Review => "Revue",
            Stage::Approved => "Approuvée",
            Stage::Merged => "Fusionnée",
        }
    }

    /// Titre de colonne sur le tableau.
    pub fn column(self) -> &'static str {
        match self {
            Stage::Draft => "Proposées",
            Stage::Ready => "Prêtes",
            Stage::Running => "En cours",
            Stage::Verifying => "Vérification",
            Stage::Review => "Revue",
            Stage::Approved => "Approuvées",
            Stage::Merged => "Fusionnées",
        }
    }

    /// Une dépendance est satisfaite quand la tâche est approuvée ou fusionnée.
    pub fn satisfies_dependents(self) -> bool {
        matches!(self, Stage::Approved | Stage::Merged)
    }
}

/// L'exception qui passe avant le reste ; une seule à la fois, la plus grave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    /// Un humain est attendu.
    Waiting,
    /// Une dépendance manque.
    Blocked,
    /// Arrêtée par un seuil ou par l'humain.
    Interrupted,
    /// Échec répété : il faut agir.
    Failed,
}

impl Flag {
    pub fn label(self) -> &'static str {
        match self {
            Flag::Waiting => "Attend ta décision",
            Flag::Blocked => "Bloquée",
            Flag::Interrupted => "Interrompue",
            Flag::Failed => "Échec",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Explorer,
    Implementer,
    Reviewer,
    BuildFixer,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Explorer => "explorer",
            Role::Implementer => "implementer",
            Role::Reviewer => "reviewer",
            Role::BuildFixer => "build-fixer",
        }
    }
}

/// La voie de facturation : elle change l'unité du budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// Abonnement Claude : budget en jetons.
    #[default]
    Subscription,
    /// API à l'usage : budget en cents de dollar.
    Api,
}

impl Lane {
    pub fn label(self) -> &'static str {
        match self {
            Lane::Subscription => "Ultra",
            Lane::Api => "API",
        }
    }

    /// Formate une quantité dans l'unité de la voie.
    pub fn format(self, amount: u64) -> String {
        match self {
            Lane::Subscription => format!("{} k", (amount + 500) / 1000),
            Lane::Api => {
                let dollars = amount / 100;
                match amount % 100 {
                    0 => format!("{dollars} $"),
                    cents => format!("{dollars},{cents:02} $"),
                }
            }
        }
    }
}

/// Les six barrières de vérification, dans l'ordre.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    Build,
    Tests,
    Format,
    Review,
    Approval,
    Merge,
}

impl GateKind {
    pub const ALL: [GateKind; 6] = [
        GateKind::Build,
        GateKind::Tests,
        GateKind::Format,
        GateKind::Review,
        GateKind::Approval,
        GateKind::Merge,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Lettre affichée dans la barrière.
    pub fn letter(self) -> char {
        ['B', 'T', 'F', 'R', 'H', 'M'][self.index()]
    }

    pub fn label(self) -> &'static str {
        ["build", "tests", "format", "revue", "approbation", "fusion"][self.index()]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateState {
    #[default]
    Pending,
    Running,
    Passed,
    Failed,
    /// Attend une décision humaine.
    Waiting,
}

impl GateState {
    fn code(self) -> char {
        match self {
            GateState::Pending => '-',
            GateState::Running => 'r',
            GateState::Passed => 'o',
            GateState::Failed => 'x',
            GateState::Waiting => 'w',
        }
    }

    fn from_code(c: char) -> Option<Self> {
        Some(match c {
            '-' => GateState::Pending,
            'r' => GateState::Running,
            'o' => GateState::Passed,
            'x' => GateState::Failed,
            'w' => GateState::Waiting,
            _ => return None,
        })
    }
}

/// L'état des six barrières, sérialisé en code compact (« oooow- »).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Gates(pub [GateState; 6]);

impl Gates {
    pub fn get(&self, kind: GateKind) -> GateState {
        self.0[kind.index()]
    }

    pub fn set(&mut self, kind: GateKind, state: GateState) {
        self.0[kind.index()] = state;
    }
}

impl fmt::Display for Gates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for g in self.0 {
            write!(f, "{}", g.code())?;
        }
        Ok(())
    }
}

impl From<Gates> for String {
    fn from(g: Gates) -> String {
        g.to_string()
    }
}

impl TryFrom<String> for Gates {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        let mut gates = Gates::default();
        let chars: Vec<char> = s.chars().collect();
        if chars.len() != 6 {
            return Err(format!("code de barrières invalide : « {s} »"));
        }
        for (i, c) in chars.into_iter().enumerate() {
            gates.0[i] = GateState::from_code(c).ok_or_else(|| format!("code de barrière inconnu : « {c} »"))?;
        }
        Ok(gates)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub intent: IntentId,
    pub title: String,
    pub brief: String,
    pub role: Role,
    pub lane: Lane,
    /// Dans l'unité de la voie (jetons ou cents).
    pub budget: u64,
    #[serde(default)]
    pub spent: u64,
    #[serde(default)]
    pub depends_on: Vec<TaskId>,
    pub stage: Stage,
    #[serde(default)]
    pub flag: Option<Flag>,
    #[serde(default)]
    pub gates: Gates,
    /// Session d'agent qui la porte.
    #[serde(default)]
    pub agent: Option<String>,
    /// Ce que fait l'agent en ce moment, en une ligne.
    #[serde(default)]
    pub activity: Option<String>,
    /// Le compte rendu de la session, donné quand elle passe la tâche en revue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Le compte rendu complet de la session, son dernier message (un audit,
    /// une analyse, le détail de ce qu'elle a fait) : relevé par Zyvro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// Ce que la tâche modifie, selon le plan : dossiers ou fichiers du dépôt.
    /// Deux tâches qui se recouvrent ne travaillent pas en même temps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touches: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Un chemin du dépôt tel qu'un plan le déclare, ramené à une forme unique :
/// barres obliques, sans « ./ » au début ni « / » à la fin.
pub fn normalize_path(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_start_matches("./").trim_matches('/');
    path.to_owned()
}

/// Deux chemins se recouvrent s'ils sont égaux ou si l'un contient l'autre
/// (« crates/a » et « crates/a/src/lib.rs », pas « crates/a » et « crates/ab »).
fn paths_overlap(a: &str, b: &str) -> bool {
    let within = |inner: &str, outer: &str| inner == outer || (inner.starts_with(outer) && inner[outer.len()..].starts_with('/'));
    within(a, b) || within(b, a)
}

impl Task {
    /// Le premier chemin que les deux tâches modifient toutes les deux. Une
    /// tâche qui ne déclare rien n'en recouvre aucune.
    pub fn overlap_with(&self, other: &Task) -> Option<&str> {
        self.touches.iter().find(|a| other.touches.iter().any(|b| paths_overlap(a, b))).map(String::as_str)
    }

    /// Pas encore commencée : proposée, ou lancée sans qu'aucune session l'ait
    /// prise. Un nouveau plan peut encore la remplacer.
    pub fn untouched(&self) -> bool {
        match self.stage {
            Stage::Draft => true,
            Stage::Ready => self.agent.is_none() && self.spent == 0 && self.summary.is_none(),
            _ => false,
        }
    }

    /// Ce que la session a fait, sinon ce qui se passe en ce moment.
    pub fn report(&self) -> Option<&str> {
        self.summary.as_deref().or(self.activity.as_deref())
    }

    /// Part du budget consommée, en pour cent (peut dépasser 100).
    pub fn budget_percent(&self) -> u32 {
        if self.budget == 0 {
            return 0;
        }
        ((self.spent.saturating_mul(100) + self.budget / 2) / self.budget).min(999) as u32
    }

    pub fn budget_label(&self) -> String {
        format!("{} / {}", self.lane.format(self.spent), self.lane.format(self.budget))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_round_trip() {
        let mut g = Gates::default();
        g.set(GateKind::Build, GateState::Passed);
        g.set(GateKind::Tests, GateState::Running);
        g.set(GateKind::Approval, GateState::Waiting);
        assert_eq!(g.to_string(), "or--w-");
        assert_eq!(Gates::try_from("or--w-".to_owned()), Ok(g));
        assert!(Gates::try_from("oo".to_owned()).is_err());
    }

    #[test]
    fn paths_overlap_only_on_a_boundary() {
        assert_eq!(normalize_path(" .\\crates\\kage_i18n\\ "), "crates/kage_i18n");
        assert!(paths_overlap("crates/a", "crates/a/src/lib.rs"));
        assert!(paths_overlap("Cargo.lock", "Cargo.lock"));
        assert!(!paths_overlap("crates/a", "crates/ab"));
        assert!(!paths_overlap("crates/a/src", "crates/b/src"));
    }

    #[test]
    fn lane_formats() {
        assert_eq!(Lane::Subscription.format(310_000), "310 k");
        assert_eq!(Lane::Api.format(480), "4,80 $");
        assert_eq!(Lane::Api.format(400), "4 $");
    }
}
