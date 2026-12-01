//! Le travail : une intention, découpée en tâches par l'agent chef.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{IntentId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    /// Attend que l'agent chef la découpe.
    Open,
    /// Découpée en tâches.
    Planned,
    Done,
    Dropped,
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
}

impl IntentStatus {
    pub fn label(self) -> &'static str {
        match self {
            IntentStatus::Open => "à découper",
            IntentStatus::Planned => "découpée",
            IntentStatus::Done => "terminée",
            IntentStatus::Dropped => "abandonnée",
        }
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
            Stage::Draft => "Brouillon",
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
            Stage::Draft => "Brouillons",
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
    pub created_at: u64,
    pub updated_at: u64,
}

impl Task {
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
    fn lane_formats() {
        assert_eq!(Lane::Subscription.format(310_000), "310 k");
        assert_eq!(Lane::Api.format(480), "4,80 $");
        assert_eq!(Lane::Api.format(400), "4 $");
    }
}
