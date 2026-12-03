//! Le modèle et l'effort de chaque agent. Le manager les choisit pour chaque
//! tâche d'après ce qu'elle demande ; l'humain peut les changer, et les
//! réglages les plafonnent. Une tâche qui revient (vérifications ou relecture
//! en échec) repart avec un cran d'effort de plus.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Les modèles Claude que les sessions peuvent prendre, du moins au plus capable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelTier {
    /// Très bon marché et rapide : le mécanique et le bien borné.
    Haiku,
    /// Le code courant : une fonctionnalité claire, un bug localisé, des tests.
    Sonnet,
    /// Le difficile : conception, code subtil, cause inconnue, audit.
    Opus,
    /// Le plus capable, et le plus cher : ce qui résiste à Opus.
    Fable,
}

impl ModelTier {
    pub const ALL: [ModelTier; 4] = [ModelTier::Haiku, ModelTier::Sonnet, ModelTier::Opus, ModelTier::Fable];

    pub fn label(self) -> &'static str {
        match self {
            ModelTier::Haiku => "Haiku",
            ModelTier::Sonnet => "Sonnet",
            ModelTier::Opus => "Opus",
            ModelTier::Fable => "Fable",
        }
    }

    /// L'alias que Claude Code comprend (`--model`).
    pub fn cli(self) -> &'static str {
        match self {
            ModelTier::Haiku => "haiku",
            ModelTier::Sonnet => "sonnet",
            ModelTier::Opus => "opus",
            ModelTier::Fable => "fable",
        }
    }

    /// Ce que pèse un de ses jetons sur la limite de l'abonnement, Sonnet valant 1
    /// (les rapports que `guide` donne au manager).
    pub fn weight(self) -> f64 {
        match self {
            ModelTier::Haiku => 0.05,
            ModelTier::Sonnet => 1.0,
            ModelTier::Opus => 2.0,
            ModelTier::Fable => 4.0,
        }
    }

    /// Le modèle d'un alias (« opus », « claude-opus-5-5 »…), s'il en est un connu.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        Self::ALL.into_iter().find(|m| name.contains(m.cli()))
    }
}

/// L'effort de réflexion, du plus léger au plus poussé. Mêmes niveaux pour
/// Claude Code (`--effort`) et Codex (`model_reasoning_effort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub const ALL: [Effort; 5] = [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh, Effort::Max];

    pub fn label(self) -> &'static str {
        match self {
            Effort::Low => "léger",
            Effort::Medium => "moyen",
            Effort::High => "élevé",
            Effort::Xhigh => "très élevé",
            Effort::Max => "maximal",
        }
    }

    /// Le niveau tel que les CLI l'écrivent.
    pub fn cli(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }

    /// `n` crans au-dessus, sans dépasser le maximum.
    pub fn raised(self, n: usize) -> Self {
        let at = Self::ALL.iter().position(|e| *e == self).unwrap_or(0);
        Self::ALL[(at + n).min(Self::ALL.len() - 1)]
    }
}

/// Ce que prend une session quand le plan ne dit rien.
pub const DEFAULT_MODEL: ModelTier = ModelTier::Sonnet;
pub const DEFAULT_EFFORT: Effort = Effort::High;

/// Le modèle et l'effort d'un lancement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub model: ModelTier,
    pub effort: Effort,
    /// Ramené au plafond des réglages.
    pub capped: bool,
    /// Crans d'effort ajoutés parce que la tâche est revenue.
    pub raised: usize,
}

impl Choice {
    /// Ce qu'une session prend : le choix du plan (ou de l'humain), un cran
    /// d'effort de plus par retour, le tout sous le plafond des réglages.
    pub fn resolve(model: Option<ModelTier>, effort: Option<Effort>, returns: usize, max_model: ModelTier, max_effort: Effort) -> Self {
        let wanted_model = model.unwrap_or(DEFAULT_MODEL);
        let wanted_effort = effort.unwrap_or(DEFAULT_EFFORT).raised(returns);
        Choice {
            model: wanted_model.min(max_model),
            effort: wanted_effort.min(max_effort),
            capped: wanted_model > max_model || wanted_effort > max_effort,
            raised: returns,
        }
    }

    /// « Sonnet · effort élevé ».
    pub fn label(&self) -> String {
        format!("{} · effort {}", self.model.label(), self.effort.label())
    }

    /// « Sonnet · élevé », pour une ligne serrée.
    pub fn short(&self) -> String {
        format!("{} · {}", self.model.label(), self.effort.label())
    }

    /// Ce qui l'a écarté du choix du plan, en clair (vide sinon).
    pub fn adjustments(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.raised > 0 {
            out.push(format!("effort relevé de {} cran{} après {} retour{}", self.raised, if self.raised > 1 { "s" } else { "" }, self.raised, if self.raised > 1 { "s" } else { "" }));
        }
        if self.capped {
            out.push("ramené au plafond des réglages".to_owned());
        }
        out
    }
}

/// Les retours d'une tâche : relectures qui demandent des changements et
/// vérifications en échec. Chacun ajoute un cran d'effort à la session suivante.
pub fn returns(state: &crate::ProjectState, task: crate::ids::TaskId) -> usize {
    let reviews = state.reviews.get(&task).map_or(0, |v| v.iter().filter(|r| r.verdict == crate::review::Verdict::Changes).count());
    let checks = state.check_runs.get(&task).map_or(0, |v| v.iter().filter(|r| !r.passed()).count());
    reviews + checks
}

/// Ce que prendra la prochaine session d'une tâche.
pub fn for_session(state: &crate::ProjectState, task: &crate::work::Task) -> Choice {
    Choice::resolve(task.model, task.effort, returns(state, task.id), state.policy.max_model, state.policy.max_effort)
}

/// Ce que le manager doit savoir pour choisir, dans sa consigne.
pub fn guide(max_model: ModelTier, max_effort: Effort) -> String {
    format!(
        "Pour chaque tâche, choisis le modèle Claude de la session (model) et son effort de réflexion (effort), d’après ce que la tâche demande vraiment, et dis pourquoi en quelques mots (choice_why). \
C’est ce qui décide de la qualité et de ce que consomme l’abonnement de l’humain : ni trop (gaspillage), ni trop peu (échecs et allers-retours, qui coûtent plus cher au total).
- haiku : très bon marché et rapide (environ 20 fois moins que sonnet). Pour le mécanique et le bien borné : renommer, déplacer, mettre une doc à jour, ajouter des cas de test à un code clair, appliquer un même changement partout.
- sonnet : le défaut pour le code courant. Une fonctionnalité bien spécifiée, un bug localisé, des tests, une petite refonte.
- opus : deux fois sonnet. Pour ce qui demande du jugement : conception d’une partie neuve, code subtil (concurrence, sécurité, performances, mémoire), refonte qui traverse plusieurs modules, bug dont la cause est inconnue, audit ou analyse d’un code qu’on ne connaît pas.
- fable : le plus capable, deux fois opus. Seulement pour ce qui a résisté à opus ou qui est clairement hors de sa portée.
Effort : low pour un changement trivial et sans ambiguïté ; medium pour une tâche courante bien spécifiée ; high dès qu’il faut du jugement ou toucher plusieurs fichiers ; xhigh pour une tâche difficile ou longue où une erreur coûte cher ; max exceptionnellement, quand la justesse compte plus que tout. \
Pour une tâche de jugement, un modèle plus capable à effort moindre vaut mieux qu’un petit modèle poussé au maximum. \
Les réglages plafonnent les sessions à {} et à l’effort {} : au-dessus, Atlas Editor ramène au plafond. Quand une tâche revient (vérifications ou relecture en échec), Atlas Editor relance sa session avec un cran d’effort de plus : inutile de viser haut « au cas où ».",
        max_model.cli(),
        max_effort.cli()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_choice_is_raised_on_returns_and_capped_by_the_settings() {
        let c = Choice::resolve(Some(ModelTier::Sonnet), Some(Effort::Medium), 0, ModelTier::Opus, Effort::Xhigh);
        assert_eq!((c.model, c.effort, c.capped), (ModelTier::Sonnet, Effort::Medium, false));
        let c = Choice::resolve(Some(ModelTier::Sonnet), Some(Effort::Medium), 2, ModelTier::Opus, Effort::Xhigh);
        assert_eq!(c.effort, Effort::Xhigh, "deux retours, deux crans");
        let c = Choice::resolve(Some(ModelTier::Fable), Some(Effort::High), 3, ModelTier::Opus, Effort::Xhigh);
        assert_eq!((c.model, c.effort, c.capped), (ModelTier::Opus, Effort::Xhigh, true));
        let c = Choice::resolve(None, None, 0, ModelTier::Fable, Effort::Max);
        assert_eq!((c.model, c.effort), (DEFAULT_MODEL, DEFAULT_EFFORT));
        assert_eq!(Effort::Max.raised(4), Effort::Max);
    }

    #[test]
    fn model_names_are_recognised() {
        assert_eq!(ModelTier::from_name("claude-sonnet-5-5"), Some(ModelTier::Sonnet));
        assert_eq!(ModelTier::from_name("opus"), Some(ModelTier::Opus));
        assert_eq!(ModelTier::from_name("gpt-6"), None);
    }
}
