//! Tokens du design system Zyvro (voir `design/zds.css`), traduits pour GPUI.
#![allow(dead_code)]
//!
//! Un seul thème, sombre. Les composants ne lisent que ces valeurs
//! sémantiques et ces échelles : aucune couleur ni taille « à la main » hors
//! de ce fichier. Toutes les tailles passent par [`u`], exprimée en rem : le
//! zoom de l'interface change la taille du rem et tout suit.

use gpui_kit::{BoxShadow, FontFeatures, Hsla, Rems, Rgba, point, px, rems, rgb, rgba};

/// Taille du rem à 100 % de zoom, en pixels.
pub const REM_PX: f32 = 16.0;

/// Une longueur du design (en px à 100 %), mise à l'échelle par le zoom.
pub fn u(px: f32) -> Rems {
    rems(px / REM_PX)
}

pub const FONT_SANS: &str = "Segoe UI";
static MONO: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// La police à chasse fixe : Cascadia Mono (livrée avec Windows 11), Consolas sinon.
pub fn font_mono() -> &'static str {
    MONO.get().copied().unwrap_or("Consolas")
}

/// Choisit la police à chasse fixe parmi celles installées (une fois, au démarrage).
pub fn pick_fonts(installed: &[String]) {
    let mono = if installed.iter().any(|f| f == "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" };
    let _ = MONO.set(mono);
}

/// Chiffres à chasse fixe : les nombres qui changent ne font pas danser la ligne.
pub fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// L'échelle typographique (px à 100 %).
pub mod text {
    /// Légendes, compteurs, raccourcis.
    pub const XXS: f32 = 10.5;
    /// Méta, libellés de section, détails de ligne.
    pub const XS: f32 = 11.0;
    /// Corps secondaire, aides.
    pub const SM: f32 = 12.0;
    /// Libellés de contrôle (boutons, lignes de liste).
    pub const CONTROL: f32 = 12.5;
    /// Corps de texte.
    pub const BASE: f32 = 13.0;
    /// Titres de carte et de section.
    pub const MD: f32 = 15.0;
    /// Titres de page.
    pub const LG: f32 = 20.0;
    /// Chiffres clés.
    pub const XL: f32 = 28.0;
}

/// Interlignes.
pub mod leading {
    pub const TIGHT: f32 = 1.25;
    pub const NORMAL: f32 = 1.45;
    pub const RELAXED: f32 = 1.6;
}

/// L'échelle d'espacement (px à 100 %), sur une grille de 2 et 4.
pub mod sp {
    pub const S1: f32 = 2.0;
    pub const S2: f32 = 4.0;
    pub const S3: f32 = 6.0;
    pub const S4: f32 = 8.0;
    pub const S5: f32 = 10.0;
    pub const S6: f32 = 12.0;
    pub const S7: f32 = 16.0;
    pub const S8: f32 = 20.0;
    pub const S9: f32 = 24.0;
    pub const S10: f32 = 32.0;
    pub const S11: f32 = 40.0;
}

/// Rayons.
pub mod radius {
    pub const XS: f32 = 3.0;
    pub const SM: f32 = 5.0;
    pub const MD: f32 = 6.0;
    pub const LG: f32 = 8.0;
    pub const XL: f32 = 12.0;
}

/// Hauteurs des contrôles et des lignes.
pub mod size {
    pub const CONTROL_SM: f32 = 24.0;
    pub const CONTROL: f32 = 28.0;
    pub const CONTROL_LG: f32 = 34.0;
    pub const ROW_COMPACT: f32 = 28.0;
    pub const ROW: f32 = 32.0;
    pub const ROW_TALL: f32 = 40.0;
    /// Largeur maximale d'une colonne de lecture (fil, accueil).
    pub const READING: f32 = 860.0;
    /// Largeur maximale d'un écran.
    pub const SCREEN: f32 = 1180.0;
}

/// Durées des transitions, en millisecondes.
pub mod motion {
    pub const FAST: u64 = 120;
    pub const BASE: u64 = 180;
    pub const SLOW: u64 = 240;
}

// Surfaces
pub fn bg_app() -> Rgba { rgb(0x0B0C10) }
pub fn bg_panel() -> Rgba { rgb(0x111319) }
pub fn bg_raised() -> Rgba { rgb(0x161921) }
pub fn bg_hover() -> Rgba { rgb(0x1D212B) }
pub fn bg_active() -> Rgba { rgb(0x242934) }
/// Fonds en creux : champs de saisie, code, pistes.
pub fn bg_inset() -> Rgba { rgb(0x0A0B0F) }
pub fn bg_selected() -> Rgba { rgba(0x4D8DFF24) }
pub fn bg_overlay() -> Rgba { rgba(0x050609A3) }
pub fn transparent() -> Rgba { rgba(0x00000000) }

// Texte
pub fn text_primary() -> Rgba { rgb(0xE8EBF1) }
pub fn text_secondary() -> Rgba { rgb(0xAEB5C2) }
pub fn text_tertiary() -> Rgba { rgb(0x8C94A3) }
pub fn text_disabled() -> Rgba { rgb(0x4A5161) }
pub fn text_link() -> Rgba { rgb(0x86B4FF) }
pub fn text_code() -> Rgba { rgb(0xD5DAE3) }
pub fn text_on_solid() -> Rgba { rgb(0xFFFFFF) }
pub fn text_on_attention() -> Rgba { rgb(0x1B1405) }

// Bordures et focus
pub fn border_subtle() -> Rgba { rgb(0x242934) }
pub fn border_default() -> Rgba { rgb(0x343A47) }
pub fn border_strong() -> Rgba { rgb(0x4A5161) }
/// Bordure discrète posée sur un aplat de couleur (touche dans un bouton primaire).
pub fn border_on_solid() -> Rgba { rgba(0xFFFFFF61) }
pub fn focus_ring() -> Rgba { rgb(0x86B4FF) }

// Action
pub fn action_primary() -> Rgba { rgb(0x2F6BEA) }
pub fn action_primary_hover() -> Rgba { rgb(0x3D78F2) }
pub fn action_primary_active() -> Rgba { rgb(0x2A5FD0) }

// Infobulles : claires sur le fond sombre.
pub fn tooltip_bg() -> Rgba { rgb(0xCDD2DB) }
pub fn tooltip_fg() -> Rgba { rgb(0x0B0C10) }
pub fn tooltip_key_border() -> Rgba { rgba(0x00000033) }

// Diff
pub fn diff_add_bg() -> Rgba { rgba(0x3DBE7E1C) }
pub fn diff_add_strong() -> Rgba { rgba(0x3DBE7E4D) }
pub fn diff_del_bg() -> Rgba { rgba(0xF0565E1C) }
pub fn diff_del_strong() -> Rgba { rgba(0xF0565E4D) }

// Identité
pub fn identity_human() -> Rgba { rgb(0x33415E) }

/// Qui fait le travail : chaque fournisseur garde sa couleur sur tous les écrans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    /// Claude Code : les sessions.
    Claude,
    /// Codex (GPT) : le manager et la relecture.
    Gpt,
    /// Zyvro lui-même : les vérifications, les fusions.
    Zyvro,
}

impl Identity {
    pub fn bg(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0x2A1F18),
            Identity::Gpt => rgb(0x14261F),
            Identity::Zyvro => Tone::Accent.subtle(),
        }
    }
    pub fn border(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0x5A3B28),
            Identity::Gpt => rgb(0x2B4E40),
            Identity::Zyvro => Tone::Accent.border(),
        }
    }
    pub fn fg(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0xF0B08A),
            Identity::Gpt => rgb(0x8FD9B6),
            Identity::Zyvro => Tone::Accent.text(),
        }
    }
}

/// Élévations : 1 pour les cartes posées, 2 pour les menus et toasts, 3 pour les dialogues.
pub fn shadow(level: u8) -> Vec<BoxShadow> {
    let ring = BoxShadow {
        color: Hsla::from(border_default()),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    let drop = |alpha: u32, y: f32, blur: f32| BoxShadow {
        color: Hsla::from(rgba(alpha)),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    match level {
        0 => Vec::new(),
        1 => vec![drop(0x0000004D, 1., 0.)],
        2 => vec![drop(0x00000073, 8., 24.), ring],
        _ => vec![drop(0x00000099, 24., 64.), ring],
    }
}

/// Les états : chacun a une teinte, une forme et un mot (jamais la couleur seule).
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

    /// Bordure d'une surface teintée (carte, bandeau, toast) : visible sans crier.
    pub fn border(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0x343A47),
            Tone::Attention => rgb(0x6B5220),
            Tone::Running => rgb(0x1F5F6F),
            Tone::Success => rgb(0x1F5C40),
            Tone::Danger => rgb(0x73303A),
            Tone::Drift => rgb(0x6E4024),
            Tone::Review => rgb(0x4C3C7A),
            Tone::Accent => rgb(0x2C4E92),
        }
    }
}
