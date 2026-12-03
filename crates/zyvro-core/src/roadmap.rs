//! La feuille de route du projet : ses jalons, rangés en « Maintenant »,
//! « Ensuite » et « Plus tard ». Un jalon est ce qu'une intention livre en
//! entier : un objectif, un périmètre, des critères de sortie vérifiables et
//! les jalons dont il dépend. Lancé, il devient une intention dont il est le
//! contrat : le manager planifie jusqu'à ce que ses critères soient atteints,
//! et la livraison validée le dit atteint. Elle ne quitte jamais la mémoire.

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
/// Longueur du périmètre d'un jalon, au plus.
pub const SCOPE_MAX_CHARS: usize = 800;
/// Critères de sortie d'un jalon, au plus, et longueur de chacun.
pub const MAX_CRITERIA: usize = 10;
pub const CRITERION_MAX_CHARS: usize = 240;
/// Longueur de ce qui prouve un critère, au plus.
pub const EVIDENCE_MAX_CHARS: usize = 300;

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
            Self::Proposed => "proposé",
            Self::Active => "actif",
            Self::Reached => "atteint",
            Self::Dropped => "écarté",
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

/// Un critère de sortie, et s'il est atteint (constaté par le manager au bilan).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub met: bool,
    /// Ce qui le montre (« npm test passe, 12 tests »), ou ce qui manque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

impl Criterion {
    pub fn new(text: String) -> Self {
        Self { text, met: false, evidence: None }
    }
}

/// Un critère constaté : son numéro (à partir de 1), atteint ou non, et pourquoi.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CriterionCheck {
    /// Numéro du critère, à partir de 1.
    pub criterion: u32,
    pub met: bool,
    /// Ce qui le montre, ou ce qui manque, en une phrase.
    #[serde(default)]
    pub evidence: String,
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
    /// L'objectif : ce que le jalon apporte.
    #[serde(default)]
    pub goal: String,
    /// Le périmètre : ce qui est dedans, ce qui est dehors.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// Les critères de sortie : tous atteints, le jalon l'est.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<Criterion>,
    /// Les jalons qui doivent être atteints avant de lancer celui-ci.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<MilestoneId>,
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

    /// Les critères encore à atteindre, avec leur numéro (à partir de 1).
    pub fn criteria_left(&self) -> Vec<(usize, &Criterion)> {
        self.criteria.iter().enumerate().filter(|(_, c)| !c.met).map(|(i, c)| (i + 1, c)).collect()
    }

    /// Tous ses critères sont atteints (et il en a).
    pub fn criteria_met(&self) -> bool {
        !self.criteria.is_empty() && self.criteria.iter().all(|c| c.met)
    }
}

/// Les jalons dont `m` dépend et qui ne sont pas encore atteints.
pub fn unmet_deps(roadmap: &[Milestone], m: &Milestone) -> Vec<MilestoneId> {
    m.depends_on.iter().copied().filter(|d| roadmap.iter().find(|o| o.id == *d).is_none_or(|o| o.status != MilestoneStatus::Reached)).collect()
}

/// La feuille de route s'épuise : hors `except`, plus aucun jalon ouvert en
/// « Maintenant » ni en « Ensuite », et aucune proposition en attente.
/// (Une feuille de route vide ne s'épuise pas : elle n'a jamais commencé.)
pub fn runs_dry(roadmap: &[Milestone], except: Option<MilestoneId>) -> bool {
    !roadmap.is_empty()
        && !roadmap.iter().any(|m| m.status == MilestoneStatus::Proposed)
        && !roadmap.iter().any(|m| Some(m.id) != except && m.status == MilestoneStatus::Active && m.horizon != Horizon::Later)
}

/// Faire dépendre `id` de `deps` créerait un cycle.
pub fn would_cycle(roadmap: &[Milestone], id: MilestoneId, deps: &[MilestoneId]) -> bool {
    let mut stack: Vec<MilestoneId> = deps.to_vec();
    let mut seen: Vec<MilestoneId> = Vec::new();
    while let Some(d) = stack.pop() {
        if d == id {
            return true;
        }
        if seen.contains(&d) {
            continue;
        }
        seen.push(d);
        if let Some(m) = roadmap.iter().find(|m| m.id == d) {
            stack.extend(m.depends_on.iter().copied());
        }
    }
    false
}

/// Où en est une étape, d'après les intentions qui la servent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Proposée par le manager, en attente de l'humain.
    Proposed,
    /// Aucune intention ne l'a encore servie.
    NotStarted,
    /// Un jalon dont il dépend n'est pas encore atteint.
    Blocked(MilestoneId),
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
            Self::Proposed => "proposé".to_owned(),
            Self::NotStarted => "pas commencé".to_owned(),
            Self::Blocked(m) => format!("après {m}"),
            Self::Running(i) => format!("en cours · {i}"),
            Self::Delivered(i) => format!("livré · {i} à valider"),
            Self::Resume => "à reprendre".to_owned(),
            Self::Reached => "atteint".to_owned(),
            Self::Dropped => "écarté".to_owned(),
        }
    }

    /// Une intention la sert en ce moment : on n'en ouvre pas une autre d'un clic.
    pub fn live(self) -> bool {
        matches!(self, Self::Running(_) | Self::Delivered(_))
    }
}

/// Ce qu'Atlas Editor (ou « Lancer » sur la feuille de route) écrit pour ouvrir
/// l'intention d'un jalon : son contrat complet. Le titre d'abord : l'intention
/// en prend son nom.
pub fn intent_text(m: &Milestone) -> String {
    let mut text = format!("{}\n\nJalon {}{LAUNCH_MARK}", m.title, m.id);
    if !m.goal.is_empty() {
        text.push_str(&format!("\n\nObjectif : {}", m.goal));
    }
    if !m.scope.is_empty() {
        text.push_str(&format!("\n\nPérimètre : {}", m.scope));
    }
    if !m.criteria.is_empty() {
        text.push_str("\n\nCritères de sortie :");
        for (n, c) in m.criteria.iter().enumerate() {
            text.push_str(&format!("\n{}. {}", n + 1, c.text));
        }
    }
    text
}

/// Ce qui suit l'identifiant du jalon dans [`intent_text`].
const LAUNCH_MARK: &str = " de la feuille de route, à livrer en entier.";

/// Un texte écrit par [`intent_text`] : il vient de la feuille de route, même
/// signé de l'humain (« Lancer » le faisait avant qu'Atlas Editor le signe).
pub fn is_launch_text(text: &str) -> bool {
    text.lines().nth(2).is_some_and(|l| l.starts_with("Jalon ") && l.trim_end().ends_with(LAUNCH_MARK))
}

/// Le début de la demande d'une première feuille de route, puis de sa suite.
const FIRST_REQUEST: &str = "Propose une feuille de route pour ce projet";
const NEXT_REQUEST: &str = "Propose la suite de la feuille de route de ce projet";

/// Ce que « Proposer la suite » (ou une première feuille de route) demande au
/// manager, au nom d'Atlas Editor : des jalons proposés, aucune tâche.
pub fn proposal_request(has_milestones: bool) -> String {
    if has_milestones {
        return format!(
            "{NEXT_REQUEST} : 2 à 5 jalons (zyvro_roadmap_add), d’après le dépôt, sa carte, ce qui est déjà livré et ce qui reste ouvert \
(la feuille de route t’est donnée plus bas). Chacun est ce qu’une intention livrera en entier, avec son objectif, son périmètre, ses critères de sortie vérifiables \
et les jalons dont il dépend, rangés en Maintenant, Ensuite et Plus tard. Ne reprends ni ce qui est atteint ni ce qui est déjà ouvert. \
Pas de tâche isolée ni de reste de tâche comme jalon. Ne planifie aucune tâche : l’humain gardera ou écartera tes propositions."
        );
    }
    format!(
        "{FIRST_REQUEST}, d’après le dépôt, sa carte et ce que tu sais : des jalons (zyvro_roadmap_add), \
chacun ce qu’une intention livrera en entier, avec son objectif, son périmètre, ses critères de sortie vérifiables et les jalons dont il dépend, \
rangés en Maintenant, Ensuite et Plus tard. Pas de tâche isolée ni de reste de tâche comme jalon : rattache-les au jalon qu’ils complètent. \
Ne planifie aucune tâche : l’humain gardera ou écartera tes propositions."
    )
}

/// Un texte écrit par [`proposal_request`], même signé de l'humain (le bouton
/// le faisait avant qu'Atlas Editor le signe).
pub fn is_proposal_request(text: &str) -> bool {
    text.starts_with(FIRST_REQUEST) || text.starts_with(NEXT_REQUEST)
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
    in_horizon(roadmap, Horizon::Now).find(|m| m.status == MilestoneStatus::Active && m.intents.is_empty() && unmet_deps(roadmap, m).is_empty())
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
            scope: String::new(),
            criteria: Vec::new(),
            depends_on: Vec::new(),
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
    fn a_launch_text_is_recognized_and_a_human_one_is_not() {
        let mut m = item(3, Horizon::Now, "VFS de production");
        assert!(is_launch_text(&intent_text(&m)));
        m.goal = "Monter les archives".into();
        assert!(is_launch_text(&intent_text(&m)));
        assert!(is_launch_text(&intent_text(&m).replace('\n', "\r\n")));
        assert!(!is_launch_text("Occupe-toi du jalon R-3 de la feuille de route, à livrer en entier."));
        assert!(!is_launch_text("Monte les archives"));
        assert!(is_proposal_request(&proposal_request(true)) && is_proposal_request(&proposal_request(false)));
        assert!(!is_proposal_request("Propose-moi un cache LRU pour les textures"));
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
    fn dependencies_hold_back_and_never_loop() {
        let mut r = vec![item(1, Horizon::Now, "Événements"), item(2, Horizon::Now, "Tâches"), item(3, Horizon::Now, "Ressources")];
        r[1].depends_on = vec![MilestoneId(1)];
        r[2].depends_on = vec![MilestoneId(2)];
        assert_eq!(unmet_deps(&r, &r[1]), vec![MilestoneId(1)]);
        assert!(would_cycle(&r, MilestoneId(1), &[MilestoneId(3)]), "1 → 3 → 2 → 1");
        assert!(!would_cycle(&r, MilestoneId(3), &[MilestoneId(1)]));
        r[0].intents.push(IntentId(1));
        assert!(next_unstarted(&r).is_none(), "R-2 attend R-1");
        r[0].status = MilestoneStatus::Reached;
        assert_eq!(next_unstarted(&r).map(|m| m.id), Some(MilestoneId(2)));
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
