//! Les commandes : la surface d'actions commune à l'humain et aux agents.
//!
//! La palette (Ctrl K), le menu de l'app et les raccourcis lisent tous ce
//! registre. Chaque commande porte un identifiant stable, pensé pour devenir
//! le nom de l'outil MCP qui l'exposera aux agents : l'interface humaine
//! n'est qu'une passerelle vers les mêmes actions.

use crate::icon::IconName;
use crate::model::Destination;
use crate::text::fold;

/// Ce qu'une commande déclenche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Navigate(Destination),
    /// Donner une intention ; l'agent chef la découpera en tâches.
    NewIntent,
    /// Suspendre ou reprendre le lancement des agents.
    ToggleAgents,
    OpenProject,
    /// Rouvrir le dernier projet fermé.
    ReopenProject,
    TogglePalette,
    ToggleAppMenu,
    /// Ferme ce qui est ouvert au-dessus (menu, puis palette).
    Dismiss,
    ToggleDoNotDisturb,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleMaximize,
    Minimize,
    Quit,
    /// « Ton tour » : la prochaine décision qui t'attend, tous fils confondus.
    NextDecision,
    /// Filtrer les intentions de la barre latérale.
    FilterIntents,
    /// Montrer tous les raccourcis clavier.
    ShowShortcuts,
    /// Chercher une nouvelle version d'Atlas Editor tout de suite.
    CheckUpdates,
    /// Revenir à la vue d'avant, ou repartir vers celle qu'on vient de quitter.
    Back,
    Forward,
    /// L'intention précédente ou suivante de la barre latérale.
    PrevIntent,
    NextIntent,
    /// Renommer l'intention ouverte.
    RenameIntent,
    /// Copier le chemin du projet à l'écran.
    CopyProjectPath,
    /// Montrer ou cacher les shells du projet, en bas de la fenêtre.
    ToggleShells,
    /// Ouvrir un nouveau shell dans le dossier du projet.
    NewShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Work,
    Navigation,
    View,
    Window,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Work => "Diriger",
            Self::Navigation => "Aller à",
            Self::View => "Affichage",
            Self::Window => "Fenêtre",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// Identifiant stable ; futur nom d'outil MCP.
    pub id: String,
    pub group: Group,
    pub title: String,
    pub hint: String,
    pub icon: IconName,
    pub keys: Vec<&'static str>,
    pub action: Action,
}

impl Command {
    fn new(
        id: impl Into<String>,
        group: Group,
        title: impl Into<String>,
        hint: impl Into<String>,
        icon: IconName,
        keys: &[&'static str],
        action: Action,
    ) -> Self {
        Self {
            id: id.into(),
            group,
            title: title.into(),
            hint: hint.into(),
            icon,
            keys: keys.to_vec(),
            action,
        }
    }
}

/// Toutes les commandes, groupées dans l'ordre d'affichage.
pub fn registry() -> Vec<Command> {
    use Action::*;
    use Group::*;

    let mut all = vec![
        Command::new(
            "zyvro_intent_new",
            Work,
            "Nouvelle intention",
            "le manager la découpe en tâches",
            IconName::Sparkle,
            &["Ctrl", "N"],
            NewIntent,
        ),
        Command::new(
            "zyvro_agents_toggle",
            Work,
            "Suspendre ou reprendre les agents",
            "plus aucun lancement tant que c’est suspendu",
            IconName::Pause,
            &[],
            ToggleAgents,
        ),
        Command::new(
            "zyvro_project_open",
            Work,
            "Ouvrir un projet…",
            "un dépôt sur ce poste",
            IconName::Folder,
            &["Ctrl", "O"],
            OpenProject,
        ),
        Command::new(
            "zyvro_project_reopen",
            Work,
            "Rouvrir un projet fermé",
            "son journal a tout gardé",
            IconName::Undo,
            &["Ctrl", "Maj", "T"],
            ReopenProject,
        ),
        Command::new(
            "zyvro_intent_rename",
            Work,
            "Renommer l’intention",
            "celle qui est ouverte",
            IconName::Edit,
            &["F2"],
            RenameIntent,
        ),
        Command::new(
            "zyvro_project_copy_path",
            Work,
            "Copier le chemin du projet",
            "le dossier du projet à l’écran",
            IconName::Copy,
            &["Ctrl", "Maj", "C"],
            CopyProjectPath,
        ),
        Command::new(
            "zyvro_shell_new",
            Work,
            "Nouveau shell",
            "un terminal dans le dossier du projet",
            IconName::Terminal,
            &["Contrôle", "Maj", "`"],
            NewShell,
        ),
        Command::new(
            "zyvro_decision_next",
            Navigation,
            "Ton tour",
            "la prochaine décision qui t’attend",
            IconName::Bell,
            &["Ctrl", "J"],
            NextDecision,
        ),
        Command::new(
            "zyvro_intent_prev",
            Navigation,
            "Intention précédente",
            "dans la barre latérale",
            IconName::Message,
            &["Alt", "↑"],
            PrevIntent,
        ),
        Command::new(
            "zyvro_intent_next",
            Navigation,
            "Intention suivante",
            "dans la barre latérale",
            IconName::Message,
            &["Alt", "↓"],
            NextIntent,
        ),
        Command::new("zyvro_shortcuts", Navigation, "Raccourcis clavier", "tous, d’un coup d’œil", IconName::Info, &["?"], ShowShortcuts),
        Command::new("zyvro_intents_filter", Navigation, "Filtrer les intentions", "par un mot du titre, du texte ou I-12", IconName::Search, &["Ctrl", "Maj", "F"], FilterIntents),
        Command::new("zyvro_back", Navigation, "Revenir", "à la vue d’avant", IconName::Undo, &["Alt", "←"], Back),
        Command::new("zyvro_forward", Navigation, "Repartir", "vers la vue quittée", IconName::ChevronRight, &["Alt", "→"], Forward),
    ];

    all.extend(Destination::ALL.into_iter().map(|d| {
        Command::new(
            format!("zyvro_go_{}", d.slug()),
            Navigation,
            d.label(),
            d.hint(),
            d.icon(),
            d.keys(),
            Navigate(d),
        )
    }));

    all.extend([
        Command::new(
            "zyvro_shells_toggle",
            View,
            "Shells",
            "montrer ou cacher les terminaux du projet",
            IconName::Terminal,
            &["Contrôle", "`"],
            ToggleShells,
        ),
        Command::new(
            "zyvro_palette",
            View,
            "Palette de commandes",
            "rechercher, commander",
            IconName::Search,
            &["Ctrl", "K"],
            TogglePalette,
        ),
        Command::new(
            "zyvro_notifications_toggle",
            View,
            "Ne pas déranger",
            "suspendre les notifications",
            IconName::BellOff,
            &[],
            ToggleDoNotDisturb,
        ),
        Command::new(
            "zyvro_zoom_in",
            View,
            "Zoom avant",
            "agrandir l’interface",
            IconName::Plus,
            &["Ctrl", "+"],
            ZoomIn,
        ),
        Command::new(
            "zyvro_zoom_out",
            View,
            "Zoom arrière",
            "réduire l’interface",
            IconName::Minus,
            &["Ctrl", "-"],
            ZoomOut,
        ),
        Command::new(
            "zyvro_zoom_reset",
            View,
            "Taille réelle",
            "zoom à 100 %",
            IconName::Eye,
            &["Ctrl", "0"],
            ZoomReset,
        ),
        Command::new(
            "zyvro_window_maximize",
            Window,
            "Agrandir ou restaurer",
            "la fenêtre",
            IconName::Square,
            &[],
            ToggleMaximize,
        ),
        Command::new(
            "zyvro_window_minimize",
            Window,
            "Réduire",
            "dans la barre des tâches",
            IconName::Minus,
            &[],
            Minimize,
        ),
        Command::new(
            "zyvro_quit",
            Window,
            "Quitter Atlas Editor",
            "les agents s’arrêtent ; fermer la fenêtre les laisse travailler",
            IconName::Close,
            &["Ctrl", "Q"],
            Quit,
        ),
        Command::new("zyvro_updates_check", Window, "Vérifier les mises à jour", "la dernière version publiée", IconName::Sparkle, &[], CheckUpdates),
    ]);
    all
}

/// Retrouve une commande par son identifiant.
pub fn by_id<'a>(commands: &'a [Command], id: &str) -> Option<&'a Command> {
    commands.iter().find(|c| c.id == id)
}

/// Filtre les commandes : chaque mot de la requête doit apparaître dans le
/// titre ou l'indice, sans tenir compte des accents ni de la casse.
pub fn search<'a>(commands: &'a [Command], query: &str) -> Vec<&'a Command> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return commands.iter().collect();
    }
    commands
        .iter()
        .filter(|c| {
            let haystack = fold(&format!("{} {}", c.title, c.hint));
            words.iter().all(|w| haystack.contains(w.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let all = registry();
        let mut ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }

    #[test]
    fn groups_are_contiguous() {
        let all = registry();
        let mut seen = Vec::new();
        for c in &all {
            if seen.last() != Some(&c.group) {
                assert!(!seen.contains(&c.group), "{:?} apparaît deux fois", c.group);
                seen.push(c.group);
            }
        }
    }

    #[test]
    fn search_ignores_accents_and_matches_all_words() {
        let all = registry();
        let titles = |q: &str| -> Vec<String> {
            search(&all, q).into_iter().map(|c| c.title.clone()).collect()
        };
        // Le titre comme l'indice comptent : « barre des tâches » répond aussi.
        assert!(titles("savoir carte").contains(&"Mémoire".to_owned()));
        assert_eq!(titles("zoom arr"), vec!["Zoom arrière"]);
        assert!(titles("intention").contains(&"Nouvelle intention".to_owned()));
        assert!(titles("introuvable").is_empty());
        assert_eq!(search(&all, "  ").len(), all.len());
    }

    #[test]
    fn every_destination_has_a_command() {
        let all = registry();
        for d in Destination::ALL {
            assert!(all.iter().any(|c| c.action == Action::Navigate(d)));
        }
    }
}
