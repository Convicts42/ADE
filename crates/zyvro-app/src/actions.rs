//! Actions GPUI et raccourcis clavier.
//!
//! Chaque action GPUI se traduit en une [`zyvro_core::Action`] : le cœur reste
//! la seule source de vérité de ce que l’app sait faire. Les accords « G puis M »
//! sont des raccourcis à deux touches natifs de GPUI (avec délai d'expiration).

use gpui_kit::{App, KeyBinding, actions};
use zyvro_core::{Action, Destination};

actions!(
    zyvro,
    [
        TogglePalette,
        ToggleAppMenu,
        Dismiss,
        NewIntent,
        OpenProject,
        ToggleDoNotDisturb,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        GoAtelier,
        GoCosts,
        GoKnowledge,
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
        PrevIntent,
        NextIntent,
        RenameIntent,
        CopyProjectPath,
        // Le fil d'intention : chercher (Ctrl+F).
        FindInThread,
    ]
);

actions!(palette, [SelectPrev, SelectNext, Confirm, Close]);

/// Contexte clavier de la fenêtre ; « overlay » est ajouté quand la palette
/// ou le menu est ouvert, pour que taper « g » dans un champ ne lance pas d'accord.
pub const WORKSPACE: &str = "Workspace";
const CHORDS: &str = "Workspace && !overlay";
const PALETTE_INPUT: &str = "Palette > Input";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", TogglePalette, None),
        KeyBinding::new("ctrl-,", GoSettings, None),
        KeyBinding::new("ctrl-n", NewIntent, None),
        KeyBinding::new("ctrl-o", OpenProject, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
        // La recherche de l'écran ouvert (la Mémoire).
        // Les onglets de projet : suivant, précédent, ou le n-ième.
        KeyBinding::new("ctrl-tab", NextProject, None),
        KeyBinding::new("ctrl-shift-tab", PrevProject, None),
        KeyBinding::new("ctrl-1", Project1, None),
        KeyBinding::new("ctrl-2", Project2, None),
        KeyBinding::new("ctrl-3", Project3, None),
        KeyBinding::new("ctrl-4", Project4, None),
        KeyBinding::new("ctrl-5", Project5, None),
        KeyBinding::new("ctrl-6", Project6, None),
        KeyBinding::new("ctrl-7", Project7, None),
        KeyBinding::new("ctrl-8", Project8, None),
        // Ctrl 9 : le dernier onglet, comme dans un navigateur.
        KeyBinding::new("ctrl-9", Project9, None),
        // « Ton tour » : la prochaine décision qui t'attend.
        KeyBinding::new("ctrl-j", NextDecision, None),
        KeyBinding::new("alt-up", PrevIntent, None),
        KeyBinding::new("alt-down", NextIntent, None),
        KeyBinding::new("f2", RenameIntent, None),
        KeyBinding::new("ctrl-shift-c", CopyProjectPath, None),
        KeyBinding::new("escape", Dismiss, Some(WORKSPACE)),
        KeyBinding::new("g n", GoAtelier, Some(CHORDS)),
        KeyBinding::new("g m", GoKnowledge, Some(CHORDS)),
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
        KeyBinding::new("escape", Close, Some("SidebarRename > Input")),
        // Le fil : Ctrl+F cherche (depuis le champ, le fil intercepte la recherche du champ).
        KeyBinding::new("ctrl-f", FindInThread, None),
        KeyBinding::new("escape", Close, Some("ThreadFind > Input")),
    ]);
}

/// L'action du cœur derrière chaque raccourci de navigation.
pub fn go(dest: Destination) -> Action {
    Action::Navigate(dest)
}
