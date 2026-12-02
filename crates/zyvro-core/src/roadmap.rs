//! La feuille de route du projet : ce que l'humain veut atteindre au-delà
//! d'une intention, rangé en « Maintenant », « Ensuite » et « Plus tard ».
//! Chaque intention s'y rattache à une étape ; le manager note ce qu'elle a
//! fait avancer et dit quand une étape est atteinte. Elle ne quitte jamais la
//! mémoire : quelques étapes, pour toute la vie du projet.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{IntentId, MilestoneId};
use crate::knowledge::{same_term, terms};

/// Notes d'avancement gardées par étape, les plus récentes.
pub const PROGRESS_KEPT: usize = 5;
/// Longueur d'un titre d'étape, au plus.
pub const TITLE_MAX_CHARS: usize = 80;
/// Longueur de ce qu'une étape vise, au plus.
pub const GOAL_MAX_CHARS: usize = 600;
/// Longueur d'une note d'avancement, au plus.
pub const PROGRESS_MAX_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Horizon {
    /// Ce sur quoi on travaille maintenant.
    Now,
    /// Ce qui vient juste après.
    Next,
    /// Plus tard, sans engagement.
    Later,
}

impl Horizon {
    pub const ALL: [Horizon; 3] = [Self::Now, Self::Next, Self::Later];

    pub fn label(self) -> &'static str {
        match self {
            Self::Now => "Maintenant",
            Self::Next => "Ensuite",
            Self::Later => "Plus tard",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MilestoneStatus {
    /// Proposée par le manager : l'humain la garde ou l'écarte.
    Proposed,
    /// Dans la feuille de route.
    Active,
    /// Ce qu'elle visait est atteint.
    Reached,
    /// Écartée : elle ne sert plus, mais reste lisible.
    Dropped,
}

impl MilestoneStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Proposed => "proposée",
            Self::Active => "active",
            Self::Reached => "atteinte",
            Self::Dropped => "écartée",
        }
    }

    /// Encore devant nous : proposée ou active.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Proposed | Self::Active)
    }
}

/// Ce qu'une intention a fait avancer, en une phrase.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<IntentId>,
    pub text: String,
    pub by: Actor,
    pub at: u64,
}

/// Qui a atteint ou écarté une étape, quand, et pourquoi.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Closing {
    pub by: Actor,
    pub at: u64,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: MilestoneId,
    pub title: String,
    /// Ce qui compte comme atteint.
    #[serde(default)]
    pub goal: String,
    pub horizon: Horizon,
    pub status: MilestoneStatus,
    pub by: Actor,
    pub at: u64,
    /// Les intentions qui s'y rattachent, dans l'ordre : le lien survit à
    /// l'archivage des intentions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intents: Vec<IntentId>,
    /// Ce qui l'a fait avancer, les plus récents à la fin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub progress: Vec<Progress>,
    /// Atteinte ou écartée : par qui, quand, pourquoi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closing>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revisions: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Milestone {
    /// Écrite par l'humain : lui seul la réécrit, la déplace ou l'écarte.
    pub fn belongs_to_human(&self) -> bool {
        self.by == Actor::Human
    }

    pub fn is_open(&self) -> bool {
        self.status.is_open()
    }

    pub fn last_progress(&self) -> Option<&Progress> {
        self.progress.last()
    }
}

/// Où en est une étape, d'après les intentions qui la servent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Proposée par le manager, en attente de l'humain.
    Proposed,
    /// Aucune intention ne l'a encore servie.
    NotStarted,
    /// Une intention y travaille.
    Running(IntentId),
    /// Une intention livrée attend que l'humain la valide.
    Delivered(IntentId),
    /// Ses intentions sont closes, mais elle n'est pas atteinte.
    Resume,
    Reached,
    Dropped,
}

impl Phase {
    pub fn label(self) -> String {
        match self {
            Self::Proposed => "proposée".to_owned(),
            Self::NotStarted => "pas commencée".to_owned(),
            Self::Running(i) => format!("en cours · {i}"),
            Self::Delivered(i) => format!("livrée · {i} à valider"),
            Self::Resume => "à reprendre".to_owned(),
            Self::Reached => "atteinte".to_owned(),
            Self::Dropped => "écartée".to_owned(),
        }
    }

    /// Une intention la sert en ce moment : on n'en ouvre pas une autre d'un clic.
    pub fn live(self) -> bool {
        matches!(self, Self::Running(_) | Self::Delivered(_))
    }
}

/// Ce que Zyvro (ou « Lancer » sur la feuille de route) écrit pour ouvrir
/// l'intention d'une étape. Le titre d'abord : l'intention en prend son nom.
pub fn intent_text(m: &Milestone) -> String {
    let mut text = format!("{}

Étape {} de la feuille de route.", m.title, m.id);
    if !m.goal.is_empty() {
        text.push_str(&format!(" Atteinte quand : {}", m.goal));
    }
    text
}

/// Une étape encore ouverte dont le titre dit la même chose.
pub fn duplicate_of<'a>(roadmap: &'a [Milestone], title: &str) -> Option<&'a Milestone> {
    let new = terms(title);
    if new.is_empty() {
        return None;
    }
    roadmap.iter().filter(|m| m.is_open()).find(|m| {
        let old = terms(&m.title);
        let common = new.iter().filter(|t| old.iter().any(|o| same_term(o, t))).count();
        let union = new.len() + old.len() - common;
        union > 0 && common * 4 >= union * 3
    })
}

/// Déplace `id` dans `horizon`, juste après `after` (en tête de l'horizon
/// sans `after`, ou si `after` n'y est pas). L'ordre de la liste est celui de
/// l'affichage, horizon par horizon.
pub fn move_to(roadmap: &mut Vec<Milestone>, id: MilestoneId, horizon: Horizon, after: Option<MilestoneId>) {
    let Some(from) = roadmap.iter().position(|m| m.id == id) else { return };
    let mut item = roadmap.remove(from);
    item.horizon = horizon;
    let at = after
        .and_then(|a| roadmap.iter().position(|m| m.id == a && m.horizon == horizon))
        .map(|i| i + 1)
        .unwrap_or_else(|| roadmap.iter().position(|m| m.horizon == horizon).unwrap_or(roadmap.len()));
    roadmap.insert(at, item);
}

/// Ajoute une étape à la fin de son horizon.
pub fn push(roadmap: &mut Vec<Milestone>, item: Milestone) {
    let last = roadmap.iter().rposition(|m| m.horizon == item.horizon);
    let at = match last {
        Some(i) => i + 1,
        None => roadmap.iter().position(|m| m.horizon > item.horizon).unwrap_or(roadmap.len()),
    };
    roadmap.insert(at, item);
}

/// La première étape active de « Maintenant » qu'aucune intention n'a encore
/// servie : celle que le réglage « Enchaîner la feuille de route » ouvrira.
pub fn next_unstarted(roadmap: &[Milestone]) -> Option<&Milestone> {
    in_horizon(roadmap, Horizon::Now).find(|m| m.status == MilestoneStatus::Active && m.intents.is_empty())
}

/// Les étapes d'un horizon, dans l'ordre.
pub fn in_horizon(roadmap: &[Milestone], horizon: Horizon) -> impl Iterator<Item = &Milestone> {
    roadmap.iter().filter(move |m| m.horizon == horizon)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, horizon: Horizon, title: &str) -> Milestone {
        Milestone {
            id: MilestoneId(id),
            title: title.into(),
            goal: String::new(),
            horizon,
            status: MilestoneStatus::Active,
            by: Actor::Human,
            at: 0,
            intents: Vec::new(),
            progress: Vec::new(),
            closed: None,
            revisions: 0,
        }
    }

    fn ids(r: &[Milestone]) -> Vec<u32> {
        r.iter().map(|m| m.id.0).collect()
    }

    #[test]
    fn items_keep_horizon_order_and_move() {
        let mut r = Vec::new();
        push(&mut r, item(1, Horizon::Later, "Portage Linux"));
        push(&mut r, item(2, Horizon::Now, "VFS de production"));
        push(&mut r, item(3, Horizon::Next, "Sauvegardes cloud"));
        push(&mut r, item(4, Horizon::Now, "Paquet Windows"));
        assert_eq!(ids(&r), vec![2, 4, 3, 1]);
        // En tête de Maintenant.
        move_to(&mut r, 4, Horizon::Now, None);
        assert_eq!(ids(&r), vec![4, 2, 3, 1]);
        // Après R-3, en Ensuite.
        move_to(&mut r, 4, Horizon::Next, Some(MilestoneId(3)));
        assert_eq!(ids(&r), vec![2, 3, 4, 1]);
        assert_eq!(r[2].horizon, Horizon::Next);
        // Vers un horizon vide : à sa place.
        move_to(&mut r, 1, Horizon::Now, Some(MilestoneId(99)));
        assert_eq!(ids(&r), vec![1, 2, 3, 4]);
    }

    fn move_to(r: &mut Vec<Milestone>, id: u32, h: Horizon, after: Option<MilestoneId>) {
        super::move_to(r, MilestoneId(id), h, after);
    }

    #[test]
    fn duplicates_are_open_items_with_the_same_title() {
        let mut r = vec![item(1, Horizon::Now, "Système de fichiers virtuel de production")];
        assert!(duplicate_of(&r, "Système de fichiers virtuel production").is_some());
        assert!(duplicate_of(&r, "Sauvegardes dans le cloud").is_none());
        r[0].status = MilestoneStatus::Reached;
        assert!(duplicate_of(&r, "Système de fichiers virtuel production").is_none());
    }
}
