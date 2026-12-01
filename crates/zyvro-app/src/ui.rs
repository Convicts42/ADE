//! Petits éléments partagés du design system : icône, touche, point d'état,
//! compteur, jauge, tuile, avatar, bouton, pastille, barrières, étiquette.

use gpui_kit::prelude::*;
use gpui_kit::{Div, ElementId, FontWeight, Rgba, SharedString, Stateful, Svg, div, img, relative, svg};
use zyvro_core::IconName;
use zyvro_core::decision::{DecisionKind, Variant};
use zyvro_core::work::{Flag, GateKind, GateState, Gates, Stage};

use crate::assets::{LOGO_PATH, Shape, icon_path, shape_path};
use crate::theme::{self, FONT_MONO, Tone, u};

/// ZButton : primaire, secondaire, fantôme, danger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

impl From<Variant> for ButtonKind {
    fn from(v: Variant) -> Self {
        match v {
            Variant::Primary => ButtonKind::Primary,
            Variant::Secondary => ButtonKind::Secondary,
            Variant::Ghost => ButtonKind::Ghost,
            Variant::Danger => ButtonKind::Danger,
        }
    }
}

/// Un bouton avec son raccourci affiché. `small` : 24 px au lieu de 28.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, key: Option<&str>, small: bool) -> Stateful<Div> {
    let (bg, fg, border, hover_bg) = match kind {
        ButtonKind::Primary => (theme::action_primary(), theme::text_on_solid(), None, theme::action_primary_hover()),
        ButtonKind::Secondary => (theme::bg_hover(), theme::text_primary(), Some(theme::border_default()), theme::border_subtle()),
        ButtonKind::Ghost => (gpui_kit::rgba(0x00000000), theme::text_secondary(), None, theme::bg_hover()),
        ButtonKind::Danger => (gpui_kit::rgba(0x00000000), Tone::Danger.text(), Some(theme::border_default()), Tone::Danger.subtle()),
    };
    let on_solid = matches!(kind, ButtonKind::Primary);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(u(if small { 5. } else { 6. }))
        .h(u(if small { 24. } else { 28. }))
        .px(u(if small { 8. } else { 12. }))
        .rounded(u(if small { 5. } else { 6. }))
        .bg(bg)
        .text_color(fg)
        .text_size(u(if small { 12. } else { 12.5 }))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .cursor_pointer()
        .when_some(border, |d, b| d.border_1().border_color(b))
        .hover(move |s| s.bg(hover_bg))
        .child(label.into())
        .when_some(key, |d, k| d.child(kbd_in_button(k, on_solid)))
}

/// ZPill : une teinte, une forme, un mot.
pub fn pill(text: impl Into<SharedString>, tone: Option<Tone>, small: bool) -> Div {
    let (bg, fg) = match tone {
        Some(t) => (t.subtle(), t.text()),
        None => (Tone::Neutral.subtle(), Tone::Neutral.text()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(if small { 5. } else { 6. }))
        .h(u(if small { 18. } else { 20. }))
        .pl(u(if small { 6. } else { 7. }))
        .pr(u(if small { 7. } else { 8. }))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_size(u(if small { 11. } else { 11.5 }))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .child(dot(tone, true))
        .child(text.into())
}

pub fn flag_tone(flag: Flag) -> Tone {
    match flag {
        Flag::Waiting | Flag::Blocked => Tone::Attention,
        Flag::Interrupted => Tone::Drift,
        Flag::Failed => Tone::Danger,
    }
}

pub fn stage_tone(stage: Stage) -> Option<Tone> {
    match stage {
        Stage::Draft => None,
        Stage::Ready => Some(Tone::Accent),
        Stage::Running | Stage::Verifying => Some(Tone::Running),
        Stage::Review | Stage::Approved => Some(Tone::Review),
        Stage::Merged => Some(Tone::Success),
    }
}

/// Icône et teinte d'un genre de décision.
pub fn decision_style(kind: DecisionKind) -> (IconName, Tone) {
    match kind {
        DecisionKind::PermShell => (IconName::Shell, Tone::Attention),
        DecisionKind::PermEdit => (IconName::Edit, Tone::Attention),
        DecisionKind::PermWeb => (IconName::Web, Tone::Attention),
        DecisionKind::Question => (IconName::Question, Tone::Attention),
        DecisionKind::Review => (IconName::Eye, Tone::Review),
        DecisionKind::Merge => (IconName::Merge, Tone::Review),
        DecisionKind::Budget => (IconName::Coins, Tone::Drift),
        DecisionKind::Fail => (IconName::Alert, Tone::Danger),
        DecisionKind::Quota => (IconName::Gauge, Tone::Attention),
        DecisionKind::Plan => (IconName::Play, Tone::Attention),
        DecisionKind::Delivery => (IconName::Check, Tone::Success),
    }
}

/// ZGates : build, tests, format, revue, approbation, fusion.
pub fn gates(g: &Gates, small: bool) -> Div {
    let size = if small { 14. } else { 18. };
    div().flex().flex_none().gap(u(3.)).children(GateKind::ALL.map(|kind| {
        let cell = div()
            .flex()
            .items_center()
            .justify_center()
            .size(u(size))
            .rounded(u(if small { 3. } else { 4. }))
            .border_1()
            .font_family(FONT_MONO)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(u(if small { 8.5 } else { 10. }))
            .line_height(relative(1.))
            .child(kind.letter().to_string());
        match g.get(kind) {
            GateState::Pending => cell.border_dashed().border_color(theme::border_default()).text_color(theme::text_tertiary()),
            GateState::Running => cell.bg(Tone::Running.subtle()).border_color(Tone::Running.solid()).text_color(Tone::Running.text()),
            GateState::Passed => cell.bg(Tone::Success.subtle()).border_color(gpui_kit::rgba(0x00000000)).text_color(Tone::Success.text()),
            GateState::Failed => cell.bg(Tone::Danger.subtle()).border_color(Tone::Danger.solid()).text_color(Tone::Danger.text()),
            GateState::Waiting => cell.bg(Tone::Attention.subtle()).border_color(Tone::Attention.solid()).text_color(Tone::Attention.text()),
        }
    }))
}

/// ZTag : une étiquette qui informe.
pub fn tag(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(5.))
        .h(u(20.))
        .px(u(6.))
        .rounded(u(4.))
        .border_1()
        .border_color(theme::border_subtle())
        .text_color(theme::text_secondary())
        .text_size(u(11.5))
        .line_height(relative(1.))
        .whitespace_nowrap()
        .min_w_0()
        .overflow_hidden()
        .child(text.into())
}

/// Une carte (surface surélevée).
pub fn card() -> Div {
    div().bg(theme::bg_raised()).border_1().border_color(theme::border_subtle()).rounded(u(8.))
}

/// Durée écoulée, lisible : « à l'instant », « il y a 4 min ».
pub fn ago(at_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(at_ms) / 1000;
    match s {
        0..=59 => "à l’instant".to_owned(),
        60..=3599 => format!("il y a {} min", s / 60),
        3600..=86_399 => format!("il y a {} h", s / 3600),
        _ => format!("il y a {} j", s / 86_400),
    }
}

/// Nom du groupe de survol : un conteneur marqué `.group(HOVER)` fait changer
/// la couleur des icônes créées par [`icon_hover`] quand on le survole.
pub const HOVER: &str = "zyvro-hover";

/// ZIcon : une icône en trait. GPUI ne transmet pas la couleur du texte aux
/// SVG : elle est donc toujours explicite.
pub fn icon(name: IconName, size: f32, color: Rgba) -> Svg {
    svg().path(icon_path(name, size)).size(u(size)).flex_none().text_color(color)
}

/// Icône qui prend `hover` quand son conteneur `.group(HOVER)` est survolé.
pub fn icon_hover(name: IconName, size: f32, color: Rgba, hover: Rgba) -> Svg {
    icon(name, size, color).group_hover(HOVER, move |s| s.text_color(hover))
}

/// Le logo Zyvro (le dégradé de marque lui est réservé).
pub fn logo(size: f32) -> impl IntoElement {
    img(LOGO_PATH).size(u(size)).flex_none()
}

/// Une touche de clavier.
pub fn kbd(label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(18.))
        .min_w(u(18.))
        .px(u(4.))
        .rounded(u(4.))
        .border_1()
        .border_b_2()
        .border_color(theme::border_default())
        .bg(theme::bg_raised())
        .text_color(theme::text_secondary())
        .font_family(FONT_MONO)
        .text_size(u(10.5))
        .line_height(relative(1.))
        .child(label.into())
}

/// Plusieurs touches côte à côte (« Ctrl K », « G P »).
pub fn kbd_group(keys: &[&str]) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(3.))
        .children(keys.iter().map(|k| kbd(SharedString::from(k.to_string()))))
}

/// Touche discrète, à l'intérieur d'un bouton.
pub fn kbd_in_button(label: &str, on_solid: bool) -> Div {
    let color = if on_solid { theme::text_on_solid() } else { theme::text_tertiary() };
    let border = if on_solid { gpui_kit::rgba(0xFFFFFF61) } else { theme::border_default() };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(14.))
        .min_w(u(14.))
        .px(u(3.))
        .rounded(u(3.))
        .border_1()
        .border_color(border)
        .text_color(color)
        .font_family(FONT_MONO)
        .text_size(u(9.5))
        .line_height(relative(1.))
        .child(label.to_string())
}

/// Point d'état : la forme dit l'état autant que la couleur.
pub fn dot(tone: Option<Tone>, small: bool) -> impl IntoElement {
    let s = if small { 6. } else { 8. };
    match tone {
        // Anneau : ça tourne.
        Some(Tone::Running) => div()
            .flex_none()
            .size(u(s + 1.))
            .rounded_full()
            .border(u(if small { 1.5 } else { 2. }))
            .border_color(Tone::Running.solid())
            .into_any_element(),
        // Losange : un humain est attendu.
        Some(Tone::Attention) => shape(Shape::Diamond, s + 1., Tone::Attention.solid()).into_any_element(),
        // Triangle : un seuil est franchi.
        Some(Tone::Drift) => shape(Shape::Triangle, s + 1., Tone::Drift.solid()).into_any_element(),
        // Carré : échec.
        Some(Tone::Danger) => div()
            .flex_none()
            .size(u(s))
            .rounded(u(1.5))
            .bg(Tone::Danger.solid())
            .into_any_element(),
        Some(Tone::Accent) => disc(s, Tone::Accent.text()).into_any_element(),
        Some(tone) => disc(s, tone.solid()).into_any_element(),
        None => disc(s, Tone::Neutral.solid()).into_any_element(),
    }
}

fn disc(size: f32, color: Rgba) -> Div {
    div().flex_none().size(u(size)).rounded_full().bg(color)
}

fn shape(shape: Shape, size: f32, color: Rgba) -> Svg {
    svg().path(shape_path(shape)).size(u(size)).flex_none().text_color(color)
}

/// Compteur ambre : n'apparaît que si quelqu'un est attendu.
pub fn badge(count: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(16.))
        .min_w(u(16.))
        .px(u(4.))
        .rounded_full()
        .bg(Tone::Attention.solid())
        .text_color(theme::text_on_attention())
        .text_size(u(10.5))
        .font_weight(FontWeight::BOLD)
        .line_height(relative(1.))
        .child(count.to_string())
}

/// Jauge : neutre sous le seuil, colorée au-delà ; un repère marque le seuil.
pub fn meter(percent: u8, tone: Option<Tone>, width: f32, threshold: f32) -> Div {
    let fill = tone.map_or(theme::text_tertiary(), Tone::solid);
    div()
        .relative()
        .flex_none()
        .w(u(width))
        .h(u(4.))
        .rounded_full()
        .bg(theme::border_subtle())
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(f32::from(percent.min(100)) / 100.))
                .rounded_full()
                .bg(fill),
        )
        .child(
            div()
                .absolute()
                .top(u(-3.))
                .bottom(u(-3.))
                .left(relative(threshold))
                .w(u(2.))
                .rounded(u(1.))
                .bg(theme::text_secondary()),
        )
}

/// Tuile d'icône : la teinte dit le rôle.
pub fn tile(name: IconName, tile_size: f32, icon_size: f32, tone: Option<Tone>) -> Div {
    let (bg, fg) = match tone {
        Some(t) => (t.subtle(), t.text()),
        None => (Tone::Neutral.subtle(), theme::text_secondary()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(tile_size))
        .rounded(u(if tile_size >= 40. { 10. } else if tile_size >= 32. { 8. } else { 6. }))
        .bg(bg)
        .child(icon(name, icon_size, fg))
}

/// ZMark humain : des initiales sur l'ardoise.
pub fn avatar(initials: &str, size: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(size))
        .rounded_full()
        .bg(theme::identity_human())
        .text_color(theme::text_primary())
        .text_size(u(if size <= 20. { 9. } else { 10. }))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.))
        .child(initials.to_string())
}

/// Libellé de section : petites capitales grises.
pub fn label(text: &str) -> Div {
    div()
        .text_size(u(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_tertiary())
        .child(text.to_uppercase())
}

/// Séparateur vertical.
pub fn vdivider() -> Div {
    div().w(u(1.)).flex_none().self_stretch().bg(theme::border_subtle())
}
