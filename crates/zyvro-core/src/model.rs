//! Modèle du domaine, tel que la coque le montre.
//!
//! Zyvro est un atelier où les agents écrivent le code et où l'humain dirige :
//! l'humain donne une intention, un agent chef la découpe en tâches et les
//! répartit entre des agents parallèles ; Zyvro ne sollicite l'humain que
//! quand une décision lui revient.

use crate::icon::IconName;

/// Les destinations du rail. Réglages vit en bas du rail, à part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Gateway,
    NeedsYou,
    Tasks,
    Agents,
    Costs,
    Knowledge,
    Settings,
}

impl Destination {
    /// Les six destinations du haut du rail, dans l'ordre.
    pub const RAIL: [Destination; 6] = [
        Self::Gateway,
        Self::NeedsYou,
        Self::Tasks,
        Self::Agents,
        Self::Costs,
        Self::Knowledge,
    ];

    pub const ALL: [Destination; 7] = [
        Self::Gateway,
        Self::NeedsYou,
        Self::Tasks,
        Self::Agents,
        Self::Costs,
        Self::Knowledge,
        Self::Settings,
    ];

    /// Nom court (rail, palette, en-tête d'écran).
    pub fn label(self) -> &'static str {
        match self {
            Self::Gateway => "Passerelle",
            Self::NeedsYou => "Needs you",
            Self::Tasks => "Tâches",
            Self::Agents => "Agents",
            Self::Costs => "Coûts",
            Self::Knowledge => "Savoir",
            Self::Settings => "Réglages",
        }
    }

    /// Nom long, pour l'infobulle du rail.
    pub fn title(self) -> &'static str {
        match self {
            Self::Agents => "Agents : le manager et ses sessions",
            Self::Costs => "Coûts et limites des abonnements",
            Self::Knowledge => "Savoir du projet",
            other => other.label(),
        }
    }

    /// Indice court affiché à côté du nom dans la palette.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Gateway => "vue d’ensemble",
            Self::NeedsYou => "décisions qui t’attendent",
            Self::Tasks => "tableau des tâches",
            Self::Agents => "manager, sessions, sous-agents",
            Self::Costs => "jetons, limites des abonnements",
            Self::Knowledge => "décisions et mémoire du projet",
            Self::Settings => "fournisseurs, permissions, notifications",
        }
    }

    /// Ce que l'écran montre, en une phrase.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Gateway => {
                "Ce qui demande quelqu’un en haut, ce qui avance en dessous. Quand rien ne bouge, tout va bien."
            }
            Self::NeedsYou => {
                "Seules les décisions qui te reviennent vraiment : pourquoi, quoi, quel risque, puis des actions en un clic."
            }
            Self::Tasks => {
                "Ton intention, découpée en tâches par l’agent chef. Tu suis l’avancement ; l’exception passe avant le reste."
            }
            Self::Agents => {
                "Le manager répartit, les sessions codent en parallèle, leurs sous-agents explorent, implémentent et relisent."
            }
            Self::Costs => {
                "Ce que consomment les agents et où en sont les abonnements : des jauges grises qui ne prennent la couleur qu’au-delà d’un seuil."
            }
            Self::Knowledge => {
                "Tes décisions et le savoir du projet, conservés pour les agents qui viennent après."
            }
            Self::Settings => "Fournisseurs, permissions, notifications et raccourcis.",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Gateway => IconName::Dashboard,
            Self::NeedsYou => IconName::Inbox,
            Self::Tasks => IconName::Kanban,
            Self::Agents => IconName::Agents,
            Self::Costs => IconName::Gauge,
            Self::Knowledge => IconName::Book,
            Self::Settings => IconName::Sliders,
        }
    }

    /// Identifiant stable, utilisé dans les noms de commandes.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Gateway => "gateway",
            Self::NeedsYou => "needs_you",
            Self::Tasks => "tasks",
            Self::Agents => "agents",
            Self::Costs => "costs",
            Self::Knowledge => "knowledge",
            Self::Settings => "settings",
        }
    }

    /// Raccourci affiché : « G puis P » pour le rail, « Ctrl , » pour Réglages.
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Gateway => &["G", "P"],
            Self::NeedsYou => &["G", "N"],
            Self::Tasks => &["G", "T"],
            Self::Agents => &["G", "A"],
            Self::Costs => &["G", "C"],
            Self::Knowledge => &["G", "B"],
            Self::Settings => &["Ctrl", ","],
        }
    }

    /// Destination atteinte par l'accord « G puis <c> ».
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
        match percent {
            90.. => Self::Critical,
            80.. => Self::Warn,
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
    fn chords_map_to_rail_destinations() {
        assert_eq!(Destination::from_chord('p'), Some(Destination::Gateway));
        assert_eq!(Destination::from_chord('B'), Some(Destination::Knowledge));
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
