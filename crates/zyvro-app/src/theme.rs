//! L'identité « Atelier » de Zyvro (maquettes : `design/atelier/`), traduite
//! pour GPUI.
//!
//! Graphite chaud, texte ivoire, cuivre réservé à l'action et à la sélection,
//! états aux teintes de pigments naturels (safran, ardoise, sauge, brique,
//! bruyère). Les zones se séparent par le ton des surfaces, pas par des
//! bordures. Titres éditoriaux en Instrument Serif, interface en Inter, code
//! en JetBrains Mono : polices embarquées, licence OFL (`assets/fonts`).
//!
//! Les composants ne lisent que ces valeurs sémantiques et ces échelles :
//! aucune couleur ni taille « à la main » hors de ce fichier. Toutes les
//! tailles passent par [`u`], exprimée en rem : le zoom de l'interface change
//! la taille du rem et tout suit.

#![allow(dead_code)]

use std::borrow::Cow;

use gpui_kit::{BoxShadow, FontFeatures, Hsla, LinearColorStop, Rems, Rgba, linear_color_stop, linear_gradient, point, px, rems, rgb, rgba};

/// Taille du rem à 100 % de zoom, en pixels.
pub const REM_PX: f32 = 16.0;

/// Une longueur du design (en px à 100 %), mise à l'échelle par le zoom.
pub fn u(px: f32) -> Rems {
    rems(px / REM_PX)
}

// ---------------------------------------------------------------------------
// Polices
// ---------------------------------------------------------------------------

/// L'interface.
pub const FONT_SANS: &str = "Inter";
/// Les titres éditoriaux (titre du fil, des écrans, grands chiffres).
pub const FONT_SERIF: &str = "Instrument Serif";

/// Les polices embarquées, à donner au système de texte au démarrage. Les
/// octets restent dans l'exécutable (pas de copie en mémoire).
pub fn embedded_fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! font {
        ($file:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../assets/fonts/", $file)).as_slice())
        };
    }
    vec![
        font!("Inter-Regular.ttf"),
        font!("Inter-Italic.ttf"),
        font!("Inter-Medium.ttf"),
        font!("Inter-SemiBold.ttf"),
        font!("Inter-Bold.ttf"),
        font!("InstrumentSerif-Regular.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Medium.ttf"),
        font!("JetBrainsMono-SemiBold.ttf"),
    ]
}

static MONO: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// La police à chasse fixe : JetBrains Mono (embarquée), Consolas en dernier recours.
pub fn font_mono() -> &'static str {
    MONO.get().copied().unwrap_or("JetBrains Mono")
}

/// Vérifie, une fois au démarrage, que la police à chasse fixe est bien là.
pub fn pick_fonts(installed: &[String]) {
    let mono = if installed.iter().any(|f| f == "JetBrains Mono") { "JetBrains Mono" } else { "Consolas" };
    let _ = MONO.set(mono);
}

/// Chiffres à chasse fixe : les nombres qui changent ne font pas danser la ligne.
pub fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

// ---------------------------------------------------------------------------
// Échelles
// ---------------------------------------------------------------------------

/// L'échelle typographique (px à 100 %). Rien sous 11,5 px.
pub mod text {
    /// Compteurs, touches, légendes de graphique.
    pub const XXS: f32 = 11.5;
    /// Méta, libellés de section (petites capitales), détails de ligne.
    pub const XS: f32 = 12.0;
    /// Corps secondaire, aides.
    pub const SM: f32 = 13.0;
    /// Libellés de contrôle (boutons, lignes de liste).
    pub const CONTROL: f32 = 14.0;
    /// Corps de texte.
    pub const BASE: f32 = 14.0;
    /// Titres de carte et de section.
    pub const MD: f32 = 16.0;
    /// Titres de panneau (en serif).
    pub const LG: f32 = 24.0;
    /// Chiffres clés, titres d'écran (en serif).
    pub const XL: f32 = 32.0;
    /// Le titre du fil (en serif).
    pub const DISPLAY: f32 = 40.0;
}

/// Interlignes.
pub mod leading {
    pub const TIGHT: f32 = 1.2;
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
    pub const S12: f32 = 56.0;
}

/// Rayons : doux, comme des pièces posées sur l'établi.
pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 14.0;
}

/// Hauteurs des contrôles et des lignes.
pub mod size {
    pub const CONTROL_SM: f32 = 28.0;
    pub const CONTROL: f32 = 36.0;
    pub const CONTROL_LG: f32 = 40.0;
    pub const ROW_COMPACT: f32 = 30.0;
    pub const ROW: f32 = 36.0;
    pub const ROW_TALL: f32 = 46.0;
    /// Largeur maximale d'une colonne de lecture (fil, accueil).
    pub const READING: f32 = 760.0;
    /// Largeur maximale d'un écran.
    pub const SCREEN: f32 = 1120.0;
}

/// Durées des transitions, en millisecondes.
pub mod motion {
    pub const FAST: u64 = 120;
    pub const BASE: u64 = 180;
    pub const SLOW: u64 = 240;
}

// ---------------------------------------------------------------------------
// Surfaces : graphite chaud, du plus profond au plus haut
// ---------------------------------------------------------------------------

/// Le cadre : barre de titre, barre d'état.
pub fn bg_chrome() -> Rgba { rgb(0x110F0D) }
/// Barre latérale, panneaux latéraux.
pub fn bg_panel() -> Rgba { rgb(0x171512) }
/// Le plan de travail : le fil, les écrans.
pub fn bg_app() -> Rgba { rgb(0x1D1A17) }
/// Les cartes.
pub fn bg_raised() -> Rgba { rgb(0x25211D) }
/// Survol, champs de saisie.
pub fn bg_hover() -> Rgba { rgb(0x2E2924) }
/// Pressé, rails.
pub fn bg_active() -> Rgba { rgb(0x3A342D) }
/// Le puits : code, commandes, pistes.
pub fn bg_inset() -> Rgba { rgb(0x141210) }
/// Une ligne sélectionnée (le liseré cuivre dit la sélection, ce fond la porte).
pub fn bg_selected() -> Rgba { rgb(0x2A2520) }
pub fn bg_overlay() -> Rgba { rgba(0x0A0806B8) }
pub fn transparent() -> Rgba { rgba(0x00000000) }

// Texte
/// Ivoire.
pub fn text_primary() -> Rgba { rgb(0xF2EBDF) }
/// Lin.
pub fn text_secondary() -> Rgba { rgb(0xC4B9A8) }
/// Taupe.
pub fn text_tertiary() -> Rgba { rgb(0x93887A) }
/// Cendre.
pub fn text_disabled() -> Rgba { rgb(0x675E53) }
pub fn text_link() -> Rgba { rgb(0xE8955F) }
pub fn text_code() -> Rgba { rgb(0xE6D9C6) }
/// Le texte posé sur le cuivre : une encre sombre, pas du blanc.
pub fn text_on_solid() -> Rgba { rgb(0x1C120B) }
pub fn text_on_attention() -> Rgba { rgb(0x1C140A) }

// Bordures (rares) et focus
pub fn border_subtle() -> Rgba { rgb(0x2A2622) }
pub fn border_default() -> Rgba { rgb(0x3A342D) }
pub fn border_strong() -> Rgba { rgb(0x4D453C) }
/// Le liseré clair du haut d'une carte, comme une arête qui prend la lumière.
pub fn edge_light() -> Rgba { rgba(0xFFF0DC0A) }
/// Bordure discrète posée sur un aplat de couleur (touche dans un bouton primaire).
pub fn border_on_solid() -> Rgba { rgba(0x1C120B40) }
pub fn focus_ring() -> Rgba { rgb(0xE8955F) }

// Action : le cuivre
pub fn action_primary() -> Rgba { rgb(0xDA7F4A) }
pub fn action_primary_hover() -> Rgba { rgb(0xE8955F) }
pub fn action_primary_active() -> Rgba { rgb(0xB8642F) }
/// Lavis cuivre : fond d'une sélection forte, d'un bouton cuivre discret.
pub fn copper_wash() -> Rgba { rgba(0xDA7F4A24) }

/// Le dégradé d'un bouton primaire (du clair vers le cuivre, de haut en bas).
pub fn copper_gradient() -> gpui_kit::Background {
    gradient(action_primary_hover(), action_primary())
}

/// Le dégradé d'un bouton primaire survolé.
pub fn copper_gradient_hover() -> gpui_kit::Background {
    gradient(rgb(0xF0A672), action_primary_hover())
}

fn gradient(top: Rgba, bottom: Rgba) -> gpui_kit::Background {
    let stops: [LinearColorStop; 2] = [linear_color_stop(Hsla::from(top), 0.), linear_color_stop(Hsla::from(bottom), 1.)];
    linear_gradient(180., stops[0], stops[1])
}

// Infobulles : une carte sombre et nette.
pub fn tooltip_bg() -> Rgba { rgb(0x34302A) }
pub fn tooltip_fg() -> Rgba { rgb(0xF2EBDF) }
pub fn tooltip_key_border() -> Rgba { rgba(0xFFF0DC1F) }

// Diff
pub fn diff_add_bg() -> Rgba { rgba(0x93BF7F1F) }
pub fn diff_add_strong() -> Rgba { rgba(0x93BF7F4D) }
pub fn diff_del_bg() -> Rgba { rgba(0xE3675A1F) }
pub fn diff_del_strong() -> Rgba { rgba(0xE3675A4D) }

// Identité
pub fn identity_human() -> Rgba { rgb(0x3A3129) }
/// Les initiales de l'humain : un cuivre pâle sur l'ardoise.
pub fn identity_human_fg() -> Rgba { rgb(0xF0C9A8) }

/// Qui fait le travail : chaque fournisseur garde sa marque sur tous les écrans.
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
            Identity::Claude => rgb(0x3A2A22),
            Identity::Gpt => rgb(0x2C2B29),
            Identity::Zyvro => copper_wash(),
        }
    }
    pub fn border(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0x5A3B28),
            Identity::Gpt => rgb(0x45423D),
            Identity::Zyvro => Tone::Accent.border(),
        }
    }
    pub fn fg(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0xEDA77F),
            Identity::Gpt => rgb(0xE4DDD1),
            Identity::Zyvro => rgb(0xE8955F),
        }
    }
}

/// Élévations : 1 pour les cartes posées, 2 pour les menus et toasts, 3 pour
/// les dialogues. Chacune garde l'arête claire du haut et une ombre chaude.
pub fn shadow(level: u8) -> Vec<BoxShadow> {
    let edge = |alpha: u32| BoxShadow {
        color: Hsla::from(rgba(0xFFF0DC00 | alpha)),
        offset: point(px(0.), px(1.)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    };
    let drop = |alpha: u32, y: f32, blur: f32, spread: f32| BoxShadow {
        color: Hsla::from(rgba(alpha)),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    match level {
        0 => Vec::new(),
        1 => vec![edge(0x08), drop(0x00000059, 1., 2., 0.)],
        2 => vec![edge(0x0A), drop(0x0000008C, 8., 24., -8.), drop(0x0000004D, 2., 4., 0.)],
        _ => vec![edge(0x0D), drop(0x000000B3, 20., 48., -12.), drop(0x00000059, 4., 10., 0.)],
    }
}

/// L'ombre chaude sous un bouton cuivre.
pub fn copper_glow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: Hsla::from(rgba(0xFFE1C859)),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: Hsla::from(rgba(0xDA7F4A73)),
            offset: point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(-4.),
            inset: false,
        },
    ]
}

// ---------------------------------------------------------------------------
// Avancement et revue (chantier C)
// ---------------------------------------------------------------------------

/// Le remplissage d'une jauge cuivre (budget d'une session) : du cuivre éteint
/// vers le cuivre clair, de gauche à droite.
pub fn copper_fill() -> gpui_kit::Background {
    let stops: [LinearColorStop; 2] = [linear_color_stop(Hsla::from(rgb(0x9C7259)), 0.), linear_color_stop(Hsla::from(rgb(0xE3A07A)), 1.)];
    linear_gradient(90., stops[0], stops[1])
}

/// Le filet safran en haut d'une carte « Ton tour » : plein à gauche, il
/// s'efface aux deux tiers.
pub fn attention_rule() -> gpui_kit::Background {
    let solid = Hsla::from(Tone::Attention.solid());
    let clear = Hsla { a: 0., ..solid };
    linear_gradient(90., linear_color_stop(solid, 0.), linear_color_stop(clear, 0.7))
}

/// Le lavis sauge d'une ligne « fusionnée » : à peine teinté.
pub fn success_wash() -> Rgba { rgba(0x93BF7F0F) }

/// L'anneau discret d'une carte « Ton tour » (safran à 22 %).
pub fn attention_ring() -> Rgba { rgba(0xE9BC5B38) }

/// Le halo d'un point d'état (anneau « en cours » de la chaîne) : sa teinte à 18 %.
pub fn halo_color(color: Rgba) -> Hsla {
    Hsla { a: 0.18, ..Hsla::from(color) }
}

/// Les états : chacun a une teinte de pigment, une forme et un mot (jamais la
/// couleur seule). Le cuivre (`Accent`) reste réservé à l'action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    /// Un humain est attendu : safran.
    Attention,
    /// Ça tourne : ardoise bleue.
    Running,
    /// Réussi : sauge.
    Success,
    /// Échec : brique.
    Danger,
    /// Un seuil est franchi : rouille.
    Drift,
    /// En relecture : bruyère.
    Review,
    /// L'action, la sélection : cuivre.
    Accent,
}

impl Tone {
    pub fn solid(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0x93887A),
            Tone::Attention => rgb(0xE9BC5B),
            Tone::Running => rgb(0x84AAD6),
            Tone::Success => rgb(0x93BF7F),
            Tone::Danger => rgb(0xE3675A),
            Tone::Drift => rgb(0xD0865E),
            Tone::Review => rgb(0xB79AE0),
            Tone::Accent => rgb(0xDA7F4A),
        }
    }

    pub fn text(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0xC4B9A8),
            Tone::Attention => rgb(0xF0CB7A),
            Tone::Running => rgb(0xA3C1E3),
            Tone::Success => rgb(0xACD09B),
            Tone::Danger => rgb(0xF08A7F),
            Tone::Drift => rgb(0xE3A37F),
            Tone::Review => rgb(0xCBB5EC),
            Tone::Accent => rgb(0xE8955F),
        }
    }

    pub fn subtle(self) -> Rgba {
        match self {
            Tone::Neutral => rgba(0x93887A1F),
            Tone::Attention => rgba(0xE9BC5B21),
            Tone::Running => rgba(0x84AAD621),
            Tone::Success => rgba(0x93BF7F1F),
            Tone::Danger => rgba(0xE3675A21),
            Tone::Drift => rgba(0xD0865E21),
            Tone::Review => rgba(0xB79AE021),
            Tone::Accent => rgba(0xDA7F4A24),
        }
    }

    /// Bordure d'une surface teintée (carte, bandeau, toast) : visible sans crier.
    pub fn border(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(0x3A342D),
            Tone::Attention => rgb(0x5E4C27),
            Tone::Running => rgb(0x34465C),
            Tone::Success => rgb(0x3B4D33),
            Tone::Danger => rgb(0x5E2C27),
            Tone::Drift => rgb(0x5A3A2B),
            Tone::Review => rgb(0x4A3E5C),
            Tone::Accent => rgb(0x6B4128),
        }
    }
}

// ---------------------------------------------------------------------------
// Fil d'intention (chantier B)
// ---------------------------------------------------------------------------

/// Les initiales de l'humain : un médaillon brun chaud, des lettres pêche.
pub fn avatar_human_bg() -> Rgba { rgb(0x3B2E25) }
pub fn avatar_human_fg() -> Rgba { rgb(0xF0C9A8) }

/// Le code en ligne dans un message : pêche sur un lavis cuivre très léger.
pub fn code_inline_fg() -> Rgba { rgb(0xEDB892) }
pub fn code_inline_bg() -> Rgba { rgba(0xDA7F4A1A) }

/// Coloration des blocs de code : mots-clés cuivrés, types en paille, chaînes en sauge.
pub fn syntax_keyword() -> Rgba { rgb(0xE39A6B) }
pub fn syntax_type() -> Rgba { rgb(0xD8C38E) }
pub fn syntax_string() -> Rgba { rgb(0xACD09B) }

/// Le filet presque invisible entre deux lignes d'une carte.
pub fn hairline() -> Rgba { rgba(0xFFF0DC0B) }

/// Le liseré safran en haut de la carte « Ton tour » : il s'éteint vers la droite.
pub fn turn_rule() -> gpui_kit::Background {
    linear_gradient(90., linear_color_stop(Hsla::from(Tone::Attention.solid()), 0.), linear_color_stop(Hsla::from(rgba(0xE9BC5B00)), 0.7))
}

/// L'anneau discret de la carte « Ton tour ».
pub fn turn_ring() -> Rgba { rgba(0xE9BC5B38) }

/// Le bas de la zone qui défile se fond dans le plan de travail.
pub fn fade_to_app() -> gpui_kit::Background {
    linear_gradient(180., linear_color_stop(Hsla::from(rgba(0x1D1A1700)), 0.), linear_color_stop(Hsla::from(bg_app()), 1.))
}

/// Recherche dans le fil : les occurrences, et celle où l'on est.
pub fn find_match() -> Rgba { rgba(0xE9BC5B38) }
pub fn find_current() -> Rgba { rgba(0xE9BC5B8C) }
