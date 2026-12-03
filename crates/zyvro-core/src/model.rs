//! Modèle du domaine, tel que la coque le montre.
//!
//! Atlas Editor est un atelier où les agents écrivent le code et où l'humain dirige :
//! l'humain donne une intention, le manager la découpe en tâches et les
//! répartit entre des agents parallèles ; Atlas Editor ne sollicite l'humain que
//! quand une décision lui revient.

use crate::icon::IconName;

/// Les espaces hors des fils d'intention, en bas de la barre latérale.
/// Le travail lui-même se mène dans le fil de chaque intention.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    /// Ce qu'Atlas Editor fait seul, les agents au travail, ce qui ne relève d'aucune intention.
    Atelier,
    /// La feuille de route : ce qu'on veut atteindre au-delà des intentions.
    Roadmap,
    /// Le savoir, la carte et les décisions du projet.
    Knowledge,
    Costs,
    Settings,
}

impl Destination {
    /// Les espaces joignables par un accord « G puis … ».
    pub const RAIL: [Destination; 4] = [Self::Atelier, Self::Roadmap, Self::Knowledge, Self::Costs];

    pub const ALL: [Destination; 5] = [Self::Atelier, Self::Roadmap, Self::Knowledge, Self::Costs, Self::Settings];

    /// Nom court (barre latérale, palette, en-tête).
    pub fn label(self) -> &'static str {
        match self {
            Self::Atelier => "Maintenant",
            Self::Roadmap => "Feuille de route",
            Self::Knowledge => "Mémoire",
            Self::Costs => "Coûts",
            Self::Settings => "Réglages",
        }
    }

    /// Nom long, pour une infobulle.
    pub fn title(self) -> &'static str {
        match self {
            Self::Atelier => "Maintenant : qui travaille, la file, la consommation",
            Self::Roadmap => "Feuille de route : les jalons du projet, et ce qui les rend atteints",
            Self::Knowledge => "Mémoire : histoire, savoir et carte du projet",
            Self::Costs => "Coûts et limites des abonnements",
            Self::Settings => "Réglages",
        }
    }

    /// Indice court affiché à côté du nom dans la palette.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Atelier => "qui travaille, la file, la consommation",
            Self::Roadmap => "jalons du projet : maintenant, ensuite, plus tard",
            Self::Knowledge => "histoire, savoir et carte du projet",
            Self::Costs => "jetons, limites des abonnements",
            Self::Settings => "autonomie, vérifications, agents",
        }
    }

    /// Ce que l'espace montre, en une phrase.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Atelier => {
                "Qui travaille sur quoi, ce qui attend son tour, et ce qu’Atlas Editor a fait seul."
            }
            Self::Roadmap => "Les jalons du projet : chacun est ce qu’une intention livre en entier, jusqu’à ses critères de sortie.",
            Self::Knowledge => {
                "Ce qui dure au-delà des intentions : ce qui a été livré, ce que les agents savent, la carte du dépôt."
            }
            Self::Costs => {
                "Ce que consomment les agents et où en sont tes abonnements."
            }
            Self::Settings => "Ce qu’Atlas Editor fait seul, les vérifications du projet et l’apparence.",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Atelier => IconName::Agents,
            Self::Roadmap => IconName::Flag,
            Self::Knowledge => IconName::Book,
            Self::Costs => IconName::Gauge,
            Self::Settings => IconName::Sliders,
        }
    }

    /// Identifiant stable, utilisé dans les noms de commandes.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Atelier => "atelier",
            Self::Roadmap => "roadmap",
            Self::Knowledge => "knowledge",
            Self::Costs => "costs",
            Self::Settings => "settings",
        }
    }

    /// Raccourci affiché : « G puis A », « Ctrl , » pour Réglages.
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Atelier => &["G", "N"],
            Self::Roadmap => &["G", "F"],
            Self::Knowledge => &["G", "M"],
            Self::Costs => &["G", "C"],
            Self::Settings => &["Ctrl", ","],
        }
    }

    pub fn from_chord(c: char) -> Option<Self> {
        Self::RAIL.into_iter().find(|d| {
            let keys = d.keys();
            keys.len() == 2 && keys[0] == "G" && keys[1].eq_ignore_ascii_case(&c.to_string())
        })
    }
}

/// Ce qui se passe dans un projet, du plus calme au plus urgent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Running,
    Waiting,
    Failing,
}

impl Activity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "au repos",
            Self::Running => "agents actifs",
            Self::Waiting => "attend ta décision",
            Self::Failing => "échec à traiter",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub activity: Activity,
    /// Décisions qui attendent l'humain dans ce projet.
    pub waiting: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BuildState {
    Passed { minutes_ago: u32 },
    Running { done: u32, total: u32 },
    Failed { errors: u32 },
}

impl BuildState {
    pub fn label(&self) -> String {
        match self {
            Self::Passed { minutes_ago: 0 } => "Build réussi · à l’instant".to_owned(),
            Self::Passed { minutes_ago } => format!("Build réussi · il y a {minutes_ago} min"),
            Self::Running { done, total } => format!("Build en cours · {done} sur {total} cibles"),
            Self::Failed { errors: 1 } => "Build en échec · 1 erreur".to_owned(),
            Self::Failed { errors } => format!("Build en échec · {errors} erreurs"),
        }
    }
}

/// Seuil d'une jauge : neutre en dessous de 80 %, orange de 80 à 90 %, rouge au-delà.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Calm,
    Warn,
    Critical,
}

impl Level {
    pub fn of(percent: u8) -> Self {
        use crate::cost::{QUOTA_ASK_PERCENT, QUOTA_WARN_PERCENT};
        match percent {
            p if p >= QUOTA_ASK_PERCENT => Self::Critical,
            p if p >= QUOTA_WARN_PERCENT => Self::Warn,
            _ => Self::Calm,
        }
    }
}

/// La consommation, telle que la barre d'état la résume. Rien n'est estimé :
/// tout vient de ce que les CLI des agents ont rapporté.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    /// La limite d'abonnement Claude la plus tendue : sa fenêtre (« semaine »)
    /// et son utilisation en pour cent.
    pub claude: Option<(String, u8)>,
    /// La limite du forfait Codex la plus tendue (manager et relecteur).
    pub codex: Option<(String, u8)>,
    /// Jetons hors cache consommés aujourd'hui par les agents.
    pub today_tokens: u64,
}

/// L'humain aux commandes.
#[derive(Clone, Debug, PartialEq)]
pub struct Human {
    pub name: String,
    pub initials: String,
}

impl Human {
    /// L'utilisateur de la session du système, faute de profil.
    pub fn from_env() -> Self {
        let name = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "Toi".to_owned());
        Self { initials: initials(&name), name }
    }
}

fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let picked: String = match words.as_slice() {
        [] => "?".to_owned(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    picked.to_uppercase()
}

/// Tout ce que la coque affiche, à un instant donné. Ce qui n'est pas encore
/// mesuré reste `None` et n'est pas affiché : la coque n'invente rien.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellSnapshot {
    pub projects: Vec<Project>,
    pub branch: Option<String>,
    /// Commits locaux pas encore poussés.
    pub ahead: Option<u32>,
    pub build: Option<BuildState>,
    pub agents_active: u32,
    /// Décisions qui attendent l'humain, tous projets confondus.
    pub waiting: u32,
    pub online: bool,
    pub usage: Option<Usage>,
    pub me: Human,
}

/// Zoom de l'interface, par paliers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zoom(u16);

impl Zoom {
    pub const STEPS: [u16; 11] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];

    pub fn percent(self) -> u16 {
        self.0
    }

    pub fn factor(self) -> f64 {
        f64::from(self.0) / 100.0
    }

    pub fn zoom_in(self) -> Self {
        Self(Self::STEPS.into_iter().find(|&s| s > self.0).unwrap_or(self.0))
    }

    pub fn zoom_out(self) -> Self {
        Self(Self::STEPS.into_iter().rev().find(|&s| s < self.0).unwrap_or(self.0))
    }

    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// Le palier le plus proche d'un pourcentage retenu.
    pub fn from_percent(percent: u16) -> Self {
        Self(Self::STEPS.into_iter().min_by_key(|s| s.abs_diff(percent)).unwrap_or(100))
    }
}

impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_zoom_snaps_to_a_step() {
        assert_eq!(Zoom::from_percent(125).percent(), 125);
        assert_eq!(Zoom::from_percent(130).percent(), 125);
        assert_eq!(Zoom::from_percent(9999).percent(), 200);
    }

    #[test]
    fn chords_map_to_rail_destinations() {
        assert_eq!(Destination::from_chord('m'), Some(Destination::Knowledge));
        assert_eq!(Destination::from_chord('N'), Some(Destination::Atelier));
        assert_eq!(Destination::from_chord('f'), Some(Destination::Roadmap));
        assert_eq!(Destination::from_chord('x'), None);
    }

    #[test]
    fn levels_follow_thresholds() {
        assert_eq!(Level::of(41), Level::Calm);
        assert_eq!(Level::of(80), Level::Warn);
        assert_eq!(Level::of(92), Level::Critical);
    }

    #[test]
    fn zoom_moves_by_steps_and_stops_at_bounds() {
        let z = Zoom::default();
        assert_eq!(z.zoom_in().percent(), 110);
        assert_eq!(z.zoom_out().percent(), 90);
        let mut max = z;
        for _ in 0..20 {
            max = max.zoom_in();
        }
        assert_eq!(max.percent(), 200);
    }

    #[test]
    fn initials_from_names() {
        assert_eq!(initials("marie.dupont"), "MD");
        assert_eq!(initials("jonat"), "JO");
        assert_eq!(initials(""), "?");
    }
}
