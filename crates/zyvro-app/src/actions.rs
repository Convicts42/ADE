//! Actions GPUI et raccourcis clavier.
//!
//! Chaque action GPUI se traduit en une [`zyvro_core::Action`] : le cœur reste
//! la seule source de vérité de ce que l’app sait faire. Les accords « G puis M »
//! sont des raccourcis à deux touches natifs de GPUI (avec délai d'expiration).

use gpui_kit::{App, KeyBinding, actions};

/// La touche des raccourcis de l'app : ⌘ sur Mac, Ctrl ailleurs. Les
/// raccourcis des shells et Ctrl+Tab gardent Contrôle partout (⌘` et ⌘Tab
/// appartiennent à macOS).
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}
use zyvro_core::{Action, Destination};

actions!(
    zyvro,
    [
        TogglePalette,
        ToggleAppMenu,
        Dismiss,
        NewIntent,
        OpenProject,
        ReopenProject,
        ToggleDoNotDisturb,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        GoAtelier,
        GoCosts,
        GoKnowledge,
        GoRoadmap,
        GoSettings,
        FocusSearch,
        NextProject,
        PrevProject,
        Project1,
        Project2,
        Project3,
        Project4,
        Project5,
        Project6,
        Project7,
        Project8,
        Project9,
        NextDecision,
        NavBack,
        NavForward,
        FilterIntents,
        PrevIntent,
        NextIntent,
        RenameIntent,
        CopyProjectPath,
        // Le fil d'intention : chercher (Ctrl+F).
        FindInThread,
        // Les shells, en bas de la fenêtre.
        ToggleShells,
        NewShell,
        ShellCopy,
        ShellPaste,
        // macOS : ⌘Q quitte, ⌘W et ⌘H cachent la fenêtre (les agents continuent).
        QuitApp,
        HideApp,
    ]
);

actions!(palette, [SelectPrev, SelectNext, Confirm, Close]);

/// Contexte clavier de la fenêtre ; « overlay » est ajouté quand la palette
/// ou le menu est ouvert, pour que taper « g » dans un champ ne lance pas d'accord.
pub const WORKSPACE: &str = "Workspace";
const CHORDS: &str = "Workspace && !overlay";
const PALETTE_INPUT: &str = "Palette > Input";
/// Dans un shell, ces touches sont au shell (Ctrl+K efface la ligne, Échap
/// annule…) : les raccourcis d'Atlas Editor sur les mêmes touches s'y taisent.
/// Sur Mac, les raccourcis de l'app sont sur ⌘ : seuls ceux qui ne le sont pas se taisent.
const SHELL_KEYS: [&str; 15] =
    ["ctrl-k", "ctrl-n", "ctrl-o", "ctrl-j", "ctrl-f", "ctrl-,", "ctrl-q", "f2", "alt-up", "alt-down", "alt-left", "alt-right", "escape", "ctrl-tab", "ctrl-shift-tab"];
const SHELL_KEYS_MAC: [&str; 8] = ["f2", "alt-up", "alt-down", "alt-left", "alt-right", "escape", "ctrl-tab", "ctrl-shift-tab"];

pub fn bind_keys(cx: &mut App) {
    let muted: &[&'static str] = if cfg!(target_os = "macos") { &SHELL_KEYS_MAC } else { &SHELL_KEYS };
    cx.bind_keys(muted.iter().map(|k| KeyBinding::new(k, gpui_kit::NoAction, Some(crate::terminal::CONTEXT))));
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("cmd-w", HideApp, None),
            KeyBinding::new("cmd-h", HideApp, None),
            // Dans un shell, ⌘C et ⌘V copient et collent, comme dans Terminal.
            KeyBinding::new("cmd-c", ShellCopy, Some(crate::terminal::CONTEXT)),
            KeyBinding::new("cmd-v", ShellPaste, Some(crate::terminal::CONTEXT)),
        ]);
    }
    if !cfg!(target_os = "macos") {
        // Ctrl Q quitte (après confirmation si des agents travaillent) ; fermer la fenêtre la cache.
        cx.bind_keys([KeyBinding::new("ctrl-q", QuitApp, None)]);
    }
    cx.bind_keys([
        // Ctrl+` (Ctrl+ù sur un clavier français) : les shells du projet.
        KeyBinding::new("ctrl-`", ToggleShells, None),
        KeyBinding::new("ctrl-ù", ToggleShells, None),
        KeyBinding::new("ctrl-shift-`", NewShell, None),
        KeyBinding::new("ctrl-shift-c", ShellCopy, Some(crate::terminal::CONTEXT)),
        KeyBinding::new("ctrl-shift-v", ShellPaste, Some(crate::terminal::CONTEXT)),
    ]);
    cx.bind_keys([
        KeyBinding::new(primary!("k"), TogglePalette, None),
        KeyBinding::new(primary!(","), GoSettings, None),
        KeyBinding::new(primary!("n"), NewIntent, None),
        KeyBinding::new(primary!("o"), OpenProject, None),
        KeyBinding::new(primary!("shift-t"), ReopenProject, None),
        KeyBinding::new(primary!("="), ZoomIn, None),
        KeyBinding::new(primary!("+"), ZoomIn, None),
        KeyBinding::new(primary!("-"), ZoomOut, None),
        KeyBinding::new(primary!("0"), ZoomReset, None),
        // La recherche de l'écran ouvert (la Mémoire).
        // Les onglets de projet : suivant, précédent, ou le n-ième.
        KeyBinding::new("ctrl-tab", NextProject, None),
        KeyBinding::new("ctrl-shift-tab", PrevProject, None),
        KeyBinding::new(primary!("1"), Project1, None),
        KeyBinding::new(primary!("2"), Project2, None),
        KeyBinding::new(primary!("3"), Project3, None),
        KeyBinding::new(primary!("4"), Project4, None),
        KeyBinding::new(primary!("5"), Project5, None),
        KeyBinding::new(primary!("6"), Project6, None),
        KeyBinding::new(primary!("7"), Project7, None),
        KeyBinding::new(primary!("8"), Project8, None),
        // Ctrl 9 : le dernier onglet, comme dans un navigateur.
        KeyBinding::new(primary!("9"), Project9, None),
        // « Ton tour » : la prochaine décision qui t'attend.
        KeyBinding::new(primary!("j"), NextDecision, None),
        KeyBinding::new(primary!("shift-f"), FilterIntents, None),
        KeyBinding::new("escape", Close, Some("SidebarFilter > Input")),
        KeyBinding::new("alt-left", NavBack, None),
        KeyBinding::new("alt-right", NavForward, None),
        KeyBinding::new("alt-up", PrevIntent, None),
        KeyBinding::new("alt-down", NextIntent, None),
        KeyBinding::new("f2", RenameIntent, None),
        KeyBinding::new(primary!("shift-c"), CopyProjectPath, None),
        KeyBinding::new("escape", Dismiss, Some(WORKSPACE)),
        KeyBinding::new("g n", GoAtelier, Some(CHORDS)),
        KeyBinding::new("g m", GoKnowledge, Some(CHORDS)),
        KeyBinding::new("g f", GoRoadmap, Some(CHORDS)),
        KeyBinding::new("g r", GoSettings, Some(CHORDS)),
        KeyBinding::new("g c", GoCosts, Some(CHORDS)),
        // Dans le champ de la palette : ajoutés après ceux du champ, ils l'emportent.
        KeyBinding::new("up", SelectPrev, Some(PALETTE_INPUT)),
        KeyBinding::new("down", SelectNext, Some(PALETTE_INPUT)),
        KeyBinding::new("enter", Confirm, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Close, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Close, Some("Composer > Input")),
        KeyBinding::new("escape", Close, Some("ReviewNote > Input")),
        KeyBinding::new("escape", Close, Some("ChecksForm > Input")),
        KeyBinding::new("escape", Close, Some("KnowledgeView > Input")),
        KeyBinding::new("escape", Close, Some("RoadmapView > Input")),
        KeyBinding::new("escape", Close, Some("SidebarRename > Input")),
        // Le fil : Ctrl+F cherche (depuis le champ, le fil intercepte la recherche du champ).
        KeyBinding::new(primary!("f"), FindInThread, None),
        KeyBinding::new("escape", Close, Some("ThreadFind > Input")),
    ]);
}

/// L'action du cœur derrière chaque raccourci de navigation.
pub fn go(dest: Destination) -> Action {
    Action::Navigate(dest)
}
