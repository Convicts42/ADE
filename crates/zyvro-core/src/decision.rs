//! Tout ce qui attend un humain prend la même forme : pourquoi, quoi, quel
//! risque, puis des réponses en un clic. La réponse est enregistrée et relue
//! par les agents suivants.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{DecisionId, IntentId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    /// Lancer une commande shell.
    PermShell,
    /// Modifier des fichiers hors du périmètre prévu.
    PermEdit,
    /// Accéder au réseau.
    PermWeb,
    /// Un choix qui revient à l'humain (produit, qualité, architecture).
    Question,
    /// Une tâche est prête à relire.
    Review,
    /// Des tâches sont prêtes à fusionner.
    Merge,
    /// Une tâche a dépassé son budget.
    Budget,
    /// Échec répété.
    Fail,
    /// Seuil d'usage d'un abonnement (ancien : remplacé par un réglage).
    Quota,
    /// Un plan proposé par le manager, à lancer.
    Plan,
    /// Une intention livrée, à valider.
    Delivery,
    /// Un agent arrêté par le chien de garde : muet, trop long, relancé en boucle.
    Stuck,
}

/// Réponse à une permission shell : la commande est ajoutée aux réglages du
/// projet, et les sessions la lancent ensuite sans demander.
pub const ALWAYS: &str = "always";

/// Une réponse qu'on ne reprend pas d'un clic : abandonner une intention,
/// annuler ses fusions. L'interface la fait confirmer, au clavier comme à la souris.
pub fn irreversible(answer: &str) -> bool {
    matches!(answer.split_once('/').map_or(answer, |(verb, _)| verb), "drop" | "revert")
}

impl DecisionKind {
    pub fn label(self) -> &'static str {
        match self {
            DecisionKind::PermShell => "Permission · Shell",
            DecisionKind::PermEdit => "Permission · Édition",
            DecisionKind::PermWeb => "Permission · Web",
            DecisionKind::Question => "Question",
            DecisionKind::Review => "Revue à faire",
            DecisionKind::Merge => "Fusion à approuver",
            DecisionKind::Budget => "Budget dépassé",
            DecisionKind::Fail => "Échec répété",
            DecisionKind::Quota => "Usage Claude",
            DecisionKind::Plan => "Plan à lancer",
            DecisionKind::Delivery => "Livraison",
            DecisionKind::Stuck => "Arrêté par le chien de garde",
        }
    }

    pub fn is_permission(self) -> bool {
        matches!(self, DecisionKind::PermShell | DecisionKind::PermEdit | DecisionKind::PermWeb)
    }

    /// Réponses par défaut quand l'agent n'en propose pas.
    pub fn default_actions(self) -> Vec<DecisionAction> {
        let a = DecisionAction::new;
        match self {
            DecisionKind::PermShell => vec![
                a("once", "Autoriser une fois", Some("A"), Variant::Primary),
                a("session", "Pour la session", Some("S"), Variant::Secondary),
                a(ALWAYS, "Toujours dans ce projet", Some("T"), Variant::Secondary),
                a("deny", "Refuser", Some("R"), Variant::Danger),
            ],
            DecisionKind::PermEdit | DecisionKind::PermWeb => vec![
                a("once", "Autoriser une fois", Some("A"), Variant::Primary),
                a("session", "Pour la session", Some("S"), Variant::Secondary),
                a("deny", "Refuser", Some("R"), Variant::Danger),
            ],
            DecisionKind::Review => vec![
                a("open", "Ouvrir la revue", Some("O"), Variant::Primary),
                a("later", "Plus tard", Some("L"), Variant::Ghost),
            ],
            DecisionKind::Merge => vec![
                a("merge", "Fusionner", Some("F"), Variant::Primary),
                a("later", "Plus tard", Some("L"), Variant::Ghost),
            ],
            DecisionKind::Budget => vec![
                a("continue", "Continuer", Some("C"), Variant::Primary),
                a("stop", "Arrêter", Some("X"), Variant::Danger),
            ],
            DecisionKind::Stuck => vec![
                a("retry", "Relancer", Some("E"), Variant::Primary),
                a("stop", "Laisser", Some("L"), Variant::Ghost),
            ],
            DecisionKind::Fail => vec![
                a("retry", "Relancer", Some("E"), Variant::Primary),
                a("interrupt", "Interrompre", Some("I"), Variant::Danger),
            ],
            DecisionKind::Quota => vec![
                a("accept", "Accepter la proposition", Some("B"), Variant::Primary),
                a("ignore", "Ignorer", Some("L"), Variant::Ghost),
            ],
            // Une question propose ses propres réponses ; plan et livraison
            // reçoivent celles d'Atlas Editor.
            DecisionKind::Question | DecisionKind::Plan | DecisionKind::Delivery => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fact {
    /// « Pourquoi », « Quoi », « Risque »…
    pub label: String,
    pub text: String,
}

/// Une réponse possible à une question.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    /// Touche de la réponse, « 1 », « 2 »… Sert aussi d'identifiant.
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub text: String,
    /// La réponse que l'agent recommande.
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    Primary,
    #[default]
    Secondary,
    Ghost,
    Danger,
}

/// Une action en un clic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub variant: Variant,
}

impl DecisionAction {
    pub fn new(id: &str, label: &str, key: Option<&str>, variant: Variant) -> Self {
        Self { id: id.into(), label: label.into(), key: key.map(Into::into), variant }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    /// Clé de la réponse choisie, ou identifiant de l'action.
    pub answer: String,
    /// Libellé lisible de la réponse.
    pub label: String,
    #[serde(default)]
    pub note: Option<String>,
    pub by: Actor,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub id: DecisionId,
    pub kind: DecisionKind,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub task: Option<TaskId>,
    /// L'intention dont la décision fait partie (déduite de la tâche).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<IntentId>,
    pub requested_by: Actor,
    #[serde(default)]
    pub facts: Vec<Fact>,
    /// Commande exacte (permissions shell).
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub actions: Vec<DecisionAction>,
    pub created_at: u64,
    #[serde(default)]
    pub resolution: Option<Resolution>,
}

impl Decision {
    pub fn is_open(&self) -> bool {
        self.resolution.is_none()
    }

    /// Libellé d'une réponse (choix ou action), si elle existe.
    pub fn answer_label(&self, answer: &str) -> Option<&str> {
        self.choices
            .iter()
            .find(|c| c.key == answer)
            .map(|c| c.label.as_str())
            .or_else(|| self.actions.iter().find(|a| a.id == answer).map(|a| a.label.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seules_les_reponses_sans_retour_se_confirment() {
        assert!(irreversible("drop/I-3"));
        assert!(irreversible("revert/I-12"));
        assert!(irreversible("drop"));
        assert!(!irreversible("stop/T-4"));
        assert!(!irreversible("deny"));
        assert!(!irreversible("launch/I-3"));
        assert!(!irreversible("dropped"));
    }
}
