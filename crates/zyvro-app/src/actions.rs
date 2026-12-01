//! Actions GPUI et raccourcis clavier.
//!
//! Chaque action GPUI se traduit en une [`zyvro_core::Action`] : le cœur reste
//! la seule source de vérité de ce que l'app sait faire. Les accords « G puis P »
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
        GoGateway,
        GoNeedsYou,
        GoTasks,
        GoAgents,
        GoCosts,
        GoKnowledge,
        GoSettings,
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
        KeyBinding::new("escape", Dismiss, Some(WORKSPACE)),
        KeyBinding::new("g p", GoGateway, Some(CHORDS)),
        KeyBinding::new("g n", GoNeedsYou, Some(CHORDS)),
        KeyBinding::new("g t", GoTasks, Some(CHORDS)),
        KeyBinding::new("g a", GoAgents, Some(CHORDS)),
        KeyBinding::new("g c", GoCosts, Some(CHORDS)),
        KeyBinding::new("g b", GoKnowledge, Some(CHORDS)),
        // Dans le champ de la palette : ajoutés après ceux du champ, ils l'emportent.
        KeyBinding::new("up", SelectPrev, Some(PALETTE_INPUT)),
        KeyBinding::new("down", SelectNext, Some(PALETTE_INPUT)),
        KeyBinding::new("enter", Confirm, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Close, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Close, Some("IntentDialog > Input")),
        KeyBinding::new("escape", Close, Some("ReviewNote > Input")),
        KeyBinding::new("escape", Close, Some("ChecksForm > Input")),
        KeyBinding::new("escape", Close, Some("KnowledgeView > Input")),
    ]);
}

/// L'action du cœur derrière chaque raccourci de navigation.
pub fn go(dest: Destination) -> Action {
    Action::Navigate(dest)
}
