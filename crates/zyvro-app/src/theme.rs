//! L'Atlas Editor Design System (ZDS, `design/zyvro/zds.css`), traduit pour GPUI.
//!
//! « Une passerelle calme entre des agents et un humain » : un seul thème
//! sombre, dense, pensé pour le clavier. Gris graphite légèrement froids ; la
//! couleur ne sert qu'à dire un état (ambre en losange : attend, cyan en
//! anneau : tourne, vert : réussi, violet : revue, orange en triangle : dérive,
//! rouge en carré : échec), le bleu à l'action et à la sélection. La
//! profondeur vient des bordures ; les ombres sont réservées à ce qui flotte.
//! Inter pour lire l'interface, JetBrains Mono pour tout ce qui se copie :
//! polices embarquées, licence OFL (`assets/fonts`).
//!
//! Les composants ne lisent que ces valeurs sémantiques et ces échelles :
//! aucune couleur ni taille « à la main » hors de ce fichier. Toutes les
//! tailles passent par [`u`], exprimée en rem : le zoom de l'interface change
//! la taille du rem et tout suit.

#![allow(dead_code)]

use std::borrow::Cow;

use gpui_kit::{BoxShadow, FontFeatures, Hsla, Rems, Rgba, point, px, rems, rgb, rgba};

/// Taille du rem à 100 % de zoom, en pixels.
pub const REM_PX: f32 = 16.0;

/// Une longueur du design (en px à 100 %), mise à l'échelle par le zoom.
pub fn u(px: f32) -> Rems {
    rems(px / REM_PX)
}

// ---------------------------------------------------------------------------
// Polices
// ---------------------------------------------------------------------------

/// L'interface (`--font-sans`).
pub const FONT_SANS: &str = "Inter";
/// Les titres : la même famille, en demi-gras ; la taille fait la hiérarchie.
pub const FONT_DISPLAY: &str = "Inter";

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
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Medium.ttf"),
        font!("JetBrainsMono-SemiBold.ttf"),
    ]
}

static MONO: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// La police à chasse fixe (`--font-mono`) : JetBrains Mono (embarquée), Consolas en dernier recours.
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

/// L'échelle typographique (px à 100 %), celle du ZDS.
pub mod text {
    /// `--text-2xs` : touches clavier, compteurs.
    pub const XXS: f32 = 10.5;
    /// `--text-xs` : notes, légendes, libellés en capitales.
    pub const XS: f32 = 11.0;
    /// `--text-sm` : méta, lignes denses, code.
    pub const SM: f32 = 12.0;
    /// `--text-control` : libellés de boutons et de contrôles.
    pub const CONTROL: f32 = 12.5;
    /// `--text-md` : le texte courant, la base.
    pub const BASE: f32 = 13.0;
    /// `--text-lg` (`t-title`) : titres de carte, de dialogue, de panneau.
    pub const MD: f32 = 15.0;
    /// `t-title` aussi : titres de section et de dialogue.
    pub const LG: f32 = 15.0;
    /// `--text-2xl` : chiffres clés.
    pub const XL: f32 = 28.0;
    /// `--text-xl` (`t-heading`) : titre d'écran, titre du fil.
    pub const DISPLAY: f32 = 20.0;
}

/// Interlignes.
pub mod leading {
    pub const TIGHT: f32 = 1.25;
    pub const NORMAL: f32 = 1.45;
    pub const RELAXED: f32 = 1.6;
}

/// L'échelle d'espacement (px à 100 %), sur une grille de 4 (et ses demis).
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
    pub const S12: f32 = 48.0;
}

/// Rayons : des formes sobres.
pub mod radius {
    /// Barrières.
    pub const XS: f32 = 3.0;
    /// Touches, étiquettes.
    pub const SM: f32 = 4.0;
    /// Boutons, champs.
    pub const MD: f32 = 6.0;
    /// Cartes.
    pub const LG: f32 = 8.0;
    /// Dialogues, palette.
    pub const XL: f32 = 12.0;
}

/// Hauteurs des contrôles et des lignes.
pub mod size {
    /// `--control-sm` : listes denses, barres.
    pub const CONTROL_SM: f32 = 24.0;
    /// `--control-md` : par défaut.
    pub const CONTROL: f32 = 28.0;
    /// `--control-lg` : l'action d'un écran.
    pub const CONTROL_LG: f32 = 34.0;
    /// `--row-compact`.
    pub const ROW_COMPACT: f32 = 32.0;
    /// Une ligne de navigation (barre latérale, menu).
    pub const ROW: f32 = 32.0;
    /// `--row-comfortable` : deux lignes de texte.
    pub const ROW_TALL: f32 = 48.0;
    /// Largeur maximale d'une colonne de lecture (fil, accueil).
    pub const READING: f32 = 760.0;
    /// Largeur maximale d'un écran.
    pub const SCREEN: f32 = 1120.0;
}

/// Durées des transitions, en millisecondes.
pub mod motion {
    /// Survol, interrupteur, couleur de bordure.
    pub const FAST: u64 = 120;
    /// Menu, info-bulle, toast qui entre.
    pub const BASE: u64 = 180;
    /// Palette, dialogue, panneau qui se replie.
    pub const SLOW: u64 = 240;
}

// ---------------------------------------------------------------------------
// Primitives : gris graphite, 13 pas (`--zds-gray-*`)
// ---------------------------------------------------------------------------

mod gray {
    pub const G0: u32 = 0x07080B;
    pub const G1: u32 = 0x0B0C10;
    pub const G2: u32 = 0x111319;
    pub const G3: u32 = 0x161921;
    pub const G4: u32 = 0x1D212B;
    pub const G5: u32 = 0x242934;
    pub const G6: u32 = 0x343A47;
    pub const G7: u32 = 0x4A5161;
    pub const G8: u32 = 0x6B7383;
    pub const G9: u32 = 0x8C94A3;
    pub const G10: u32 = 0xAEB5C2;
    pub const G11: u32 = 0xCDD2DB;
    pub const G12: u32 = 0xE8EBF1;
}

// ---------------------------------------------------------------------------
// Sémantique : fonds
// ---------------------------------------------------------------------------

/// Le cadre : barre de titre (`--bg-app`, bordée d'un trait).
pub fn bg_chrome() -> Rgba { rgb(gray::G1) }
/// Panneaux, barres, colonne de contexte (`--bg-panel`).
pub fn bg_panel() -> Rgba { rgb(gray::G2) }
/// La fenêtre, le plan de travail (`--bg-app`).
pub fn bg_app() -> Rgba { rgb(gray::G1) }
/// Cartes, menus (`--bg-raised`).
pub fn bg_raised() -> Rgba { rgb(gray::G3) }
/// Survol, bouton secondaire (`--bg-hover`).
pub fn bg_hover() -> Rgba { rgb(gray::G4) }
/// Pressé, sélection forte (`--bg-active`).
pub fn bg_active() -> Rgba { rgb(gray::G5) }
/// Champs, code, terminal (`--bg-inset`).
pub fn bg_inset() -> Rgba { rgb(0x0A0B0F) }
/// Ligne sélectionnée : bleu discret (`--bg-selected`).
pub fn bg_selected() -> Rgba { rgba(0x4D8DFF24) }
/// Sous la palette, les dialogues (`--bg-overlay`).
pub fn bg_overlay() -> Rgba { rgba(0x050609A3) }
pub fn transparent() -> Rgba { rgba(0x00000000) }

// Texte
pub fn text_primary() -> Rgba { rgb(gray::G12) }
pub fn text_secondary() -> Rgba { rgb(gray::G10) }
/// Méta, labels : reste au-dessus de 4,5:1 même à 11 px.
pub fn text_tertiary() -> Rgba { rgb(gray::G9) }
/// Inactif, jamais seul.
pub fn text_disabled() -> Rgba { rgb(gray::G7) }
/// Lien, onglet actif.
pub fn text_link() -> Rgba { rgb(0x86B4FF) }
pub fn text_code() -> Rgba { rgb(0xD5DAE3) }
/// Sur le bouton principal bleu.
pub fn text_on_solid() -> Rgba { rgb(0xFFFFFF) }
/// Sur l'aplat ambre (compteur, bouton « attend »).
pub fn text_on_attention() -> Rgba { rgb(0x1B1405) }

// Bordures et focus
/// Cartes, séparateurs.
pub fn border_subtle() -> Rgba { rgb(gray::G5) }
/// Champs, boutons.
pub fn border_default() -> Rgba { rgb(gray::G6) }
/// Survol d'un champ.
pub fn border_strong() -> Rgba { rgb(gray::G7) }
/// Pas de liseré clair : la profondeur vient des bordures.
pub fn edge_light() -> Rgba { rgba(0x00000000) }
/// Bordure d'une touche posée sur le bouton principal.
pub fn border_on_solid() -> Rgba { rgba(0xFFFFFF61) }
/// L'anneau de focus : 2 px, à 2 px du bord, toujours.
pub fn focus_ring() -> Rgba { rgb(0x86B4FF) }

// Action : le bleu
pub fn action_primary() -> Rgba { rgb(0x2F6BEA) }
pub fn action_primary_hover() -> Rgba { rgb(0x3D78F2) }
pub fn action_primary_active() -> Rgba { rgb(0x2A61D6) }
/// Lavis bleu : fond d'une sélection, d'un élément recommandé.
pub fn accent_wash() -> Rgba { rgba(0x4D8DFF24) }

/// L'aplat du bouton principal : bleu plein, sans dégradé.
pub fn primary_fill() -> gpui_kit::Background {
    action_primary().into()
}

/// L'aplat du bouton principal survolé.
pub fn primary_fill_hover() -> gpui_kit::Background {
    action_primary_hover().into()
}

// Info-bulles : claires sur le sombre, comme dans le ZDS.
pub fn tooltip_bg() -> Rgba { rgb(gray::G11) }
pub fn tooltip_fg() -> Rgba { rgb(gray::G1) }
pub fn tooltip_key_border() -> Rgba { rgba(0x00000033) }

// Diff
pub fn diff_add_bg() -> Rgba { rgba(0x3DBE7E1C) }
pub fn diff_add_strong() -> Rgba { rgba(0x3DBE7E4D) }
pub fn diff_del_bg() -> Rgba { rgba(0xF0565E1C) }
pub fn diff_del_strong() -> Rgba { rgba(0xF0565E4D) }

// Identité de l'humain : l'ardoise.
pub fn identity_human() -> Rgba { rgb(0x33415E) }
pub fn identity_human_fg() -> Rgba { rgb(gray::G12) }

/// Qui fait le travail : chaque fournisseur garde sa marque sur tous les écrans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    /// Claude Code : les sessions (argile).
    Claude,
    /// Codex (GPT) : la relecture, et le manager quand il est choisi (jade).
    Gpt,
    /// Atlas Editor lui-même : les vérifications, les fusions (bleu d'action).
    Atlas,
}

impl Identity {
    /// L'identité d'un fournisseur d'agents.
    pub fn of(provider: zyvro_core::cost::Provider) -> Self {
        match provider {
            zyvro_core::cost::Provider::Claude => Identity::Claude,
            zyvro_core::cost::Provider::Codex => Identity::Gpt,
        }
    }

    pub fn bg(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0x2A1F18),
            Identity::Gpt => rgb(0x14261F),
            Identity::Atlas => Tone::Accent.subtle(),
        }
    }
    pub fn border(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0x5A3B28),
            Identity::Gpt => rgb(0x2B4E40),
            Identity::Atlas => Tone::Accent.border(),
        }
    }
    /// La couleur du logo : celle des marques (le terracotta de Claude,
    /// le blanc d'OpenAI) ; Atlas Editor garde son bleu d'action.
    pub fn logo(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0xD97757),
            Identity::Gpt => text_primary(),
            Identity::Atlas => Tone::Accent.text(),
        }
    }
    pub fn fg(self) -> Rgba {
        match self {
            Identity::Claude => rgb(0xF0B08A),
            Identity::Gpt => rgb(0x8FD9B6),
            Identity::Atlas => Tone::Accent.text(),
        }
    }
}

fn drop(alpha: u32, y: f32, blur: f32) -> BoxShadow {
    BoxShadow { color: Hsla::from(rgba(alpha)), offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(0.), inset: false }
}

/// Le trait d'un pixel autour de ce qui flotte (`0 0 0 1px --border-default`).
fn ring() -> BoxShadow {
    BoxShadow { color: Hsla::from(border_default()), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false }
}

/// Élévations : 0 pour les panneaux posés, 1 pour les cartes, 2 pour les
/// menus, toasts et info-bulles, 3 pour la palette et les dialogues.
pub fn shadow(level: u8) -> Vec<BoxShadow> {
    match level {
        0 => Vec::new(),
        1 => vec![drop(0x0000004D, 1., 0.)],
        2 => vec![drop(0x00000073, 8., 24.), ring()],
        _ => vec![drop(0x00000099, 24., 64.), ring()],
    }
}

/// Le relief du bouton principal : celui d'une carte, pas de halo.
pub fn primary_shadow() -> Vec<BoxShadow> {
    shadow(1)
}

// ---------------------------------------------------------------------------
// Avancement et revue
// ---------------------------------------------------------------------------

/// Le remplissage d'une jauge sous son seuil : gris (`--text-tertiary`). Les
/// jauges ne prennent la couleur qu'au-delà d'un seuil.
pub fn meter_fill() -> gpui_kit::Background {
    text_tertiary().into()
}

/// Le filet d'attente en haut d'une carte « Ton tour » : ambre plein.
pub fn attention_rule() -> gpui_kit::Background {
    Tone::Attention.solid().into()
}

/// Le lavis d'une ligne « fusionnée » : à peine teinté.
pub fn success_wash() -> Rgba { rgba(0x3DBE7E0F) }

/// L'anneau intérieur d'une carte qui attend (`inset 0 0 0 1px --status-attention-subtle`).
pub fn attention_ring() -> Rgba { Tone::Attention.subtle() }

/// Le halo d'un point d'état : sa teinte à 20 %.
pub fn halo_color(color: Rgba) -> Hsla {
    Hsla { a: 0.2, ..Hsla::from(color) }
}

/// Les états : un rôle, une teinte, une forme, un mot. La liste est fermée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Rien à signaler : disque gris.
    Neutral,
    /// Un humain est attendu : ambre, losange.
    Attention,
    /// Un agent travaille : cyan, anneau.
    Running,
    /// C'est fait et vérifié : vert, disque.
    Success,
    /// Il faut agir : rouge, carré.
    Danger,
    /// Un seuil est franchi : orange, triangle.
    Drift,
    /// Prêt à être relu ou fusionné : violet, disque.
    Review,
    /// Information, sélection, recommandé : bleu, disque.
    Accent,
}

impl Tone {
    pub fn solid(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(gray::G8),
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
            Tone::Neutral => rgb(gray::G10),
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

    /// Bordure d'une surface teintée (carte, bandeau, toast).
    pub fn border(self) -> Rgba {
        match self {
            Tone::Neutral => rgb(gray::G6),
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

// ---------------------------------------------------------------------------
// Fil d'intention
// ---------------------------------------------------------------------------

/// Les initiales de l'humain : l'ardoise.
pub fn avatar_human_bg() -> Rgba { identity_human() }
pub fn avatar_human_fg() -> Rgba { identity_human_fg() }

/// Le code en ligne dans un message.
pub fn code_inline_fg() -> Rgba { text_code() }
pub fn code_inline_bg() -> Rgba { bg_hover() }

/// Coloration syntaxique (`--code-*`).
pub fn syntax_keyword() -> Rgba { rgb(0xC59BFF) }
pub fn syntax_type() -> Rgba { rgb(0x75DAF2) }
pub fn syntax_string() -> Rgba { rgb(0xA3DB93) }

/// Le filet entre deux lignes d'une carte.
pub fn hairline() -> Rgba { border_subtle() }

/// Le liseré en haut de la carte « Ton tour ».
pub fn turn_rule() -> gpui_kit::Background {
    attention_rule()
}

/// La bordure de la carte « Ton tour » (`ui-card--attention`).
pub fn turn_ring() -> Rgba { Tone::Attention.solid() }

/// Le bas de la zone qui défile se fond dans le plan de travail.
pub fn fade_to_app() -> gpui_kit::Background {
    let app = Hsla::from(bg_app());
    gpui_kit::linear_gradient(180., gpui_kit::linear_color_stop(Hsla { a: 0., ..app }, 0.), gpui_kit::linear_color_stop(app, 1.))
}

/// Recherche dans le fil : les occurrences, et celle où l'on est.
pub fn find_match() -> Rgba { rgba(0xF2B23E38) }
pub fn find_current() -> Rgba { rgba(0xF2B23E8C) }
