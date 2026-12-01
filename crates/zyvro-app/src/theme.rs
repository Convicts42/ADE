//! Tokens du design system Zyvro (voir `design/zds.css`), traduits pour GPUI.
//!
//! Un seul thème, sombre. Les composants ne lisent que ces valeurs
//! sémantiques. Toutes les tailles passent par [`u`], exprimée en rem : le
//! zoom de l'interface change la taille du rem et tout suit.

use gpui_kit::{Rems, Rgba, rems, rgb, rgba};

/// Taille du rem à 100 % de zoom, en pixels.
pub const REM_PX: f32 = 16.0;

/// Une longueur du design (en px à 100 %), mise à l'échelle par le zoom.
pub fn u(px: f32) -> Rems {
    rems(px / REM_PX)
}

pub const FONT_SANS: &str = "Segoe UI";
pub const FONT_MONO: &str = "Consolas";

// Surfaces
pub fn bg_app() -> Rgba { rgb(0x0B0C10) }
pub fn bg_panel() -> Rgba { rgb(0x111319) }
pub fn bg_raised() -> Rgba { rgb(0x161921) }
pub fn bg_hover() -> Rgba { rgb(0x1D212B) }
pub fn bg_selected() -> Rgba { rgba(0x4D8DFF24) }
pub fn bg_overlay() -> Rgba { rgba(0x050609A3) }

// Texte
pub fn text_primary() -> Rgba { rgb(0xE8EBF1) }
pub fn text_secondary() -> Rgba { rgb(0xAEB5C2) }
pub fn text_tertiary() -> Rgba { rgb(0x8C94A3) }
pub fn text_on_solid() -> Rgba { rgb(0xFFFFFF) }
pub fn text_on_attention() -> Rgba { rgb(0x1B1405) }

// Bordures et focus
pub fn border_subtle() -> Rgba { rgb(0x242934) }
pub fn border_default() -> Rgba { rgb(0x343A47) }
pub fn focus_ring() -> Rgba { rgb(0x86B4FF) }

// Action
pub fn action_primary() -> Rgba { rgb(0x2F6BEA) }
pub fn action_primary_hover() -> Rgba { rgb(0x3D78F2) }

// Identité
pub fn identity_human() -> Rgba { rgb(0x33415E) }

/// Les états : chacun a une teinte, une forme et un mot (jamais la couleur seule).
/// Toutes les teintes du design system sont là, même celles qu’aucun écran
/// n’utilise encore (réussi, revue).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Attention,
    Running,
    Success,
    Danger,
    Drift,
    Review,
    Accent,
}

impl Tone {
    pub fn solid(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0x6B7383),
            Tone::Attention => rgb(0xF2B23E),
            Tone::Running => rgb(0x3CC8EA),
            Tone::Success => rgb(0x3DBE7E),
            Tone::Danger => rgb(0xF0565E),
            Tone::Drift => rgb(0xEE8438),
            Tone::Review => rgb(0xA27CFF),
            Tone::Accent => rgb(0x2F6BEA),
        }
    }

    pub fn text(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0xAEB5C2),
            Tone::Attention => rgb(0xF6C463),
            Tone::Running => rgb(0x75DAF2),
            Tone::Success => rgb(0x6AD69E),
            Tone::Danger => rgb(0xFF8A8F),
            Tone::Drift => rgb(0xF7A365),
            Tone::Review => rgb(0xBFA4FF),
            Tone::Accent => rgb(0x86B4FF),
        }
    }

    pub fn subtle(self) -> Rgba {
        match self {
            Tone::Neutral => rgba(0x8C94A31F),
            Tone::Attention => rgba(0xF2B23E21),
            Tone::Running => rgba(0x3CC8EA1F),
            Tone::Success => rgba(0x3DBE7E21),
            Tone::Danger => rgba(0xF0565E21),
            Tone::Drift => rgba(0xEE843821),
            Tone::Review => rgba(0xA27CFF24),
            Tone::Accent => rgba(0x4D8DFF24),
        }
    }
}
