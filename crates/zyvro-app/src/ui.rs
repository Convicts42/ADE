//! La bibliothèque de composants du design system Atlas Editor (voir `design/zds.css`).
//!
//! Tout écran se construit avec ces pièces : elles portent les états
//! (survol, pressé, sélectionné, focus, désactivé), les échelles de
//! `theme.rs` et le vocabulaire visuel (une teinte, une forme, un mot).
//! Un composant qui manque s'ajoute ici, pas dans l'écran qui en a besoin.

#![allow(dead_code)]

use std::time::Duration;

use gpui_kit::base::{Scrollbar, ScrollbarMode};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyView, App, Context, Div, ElementId, FontWeight, Hsla, Rgba, ScrollHandle, SharedString, Stateful, Svg, Window, div, img,
    pulsating_between, relative, svg,
};
use zyvro_core::IconName;
use zyvro_core::decision::{DecisionKind, Variant};
use zyvro_core::work::{Flag, GateKind, GateState, Gates, Stage};

use crate::assets::{LOGO_PATH, Shape, icon_path, shape_path};
use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};

// ---------------------------------------------------------------------------
// Boutons
// ---------------------------------------------------------------------------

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

/// Habille un cadre de bouton selon son genre (`.ui-btn`) : principal bleu
/// plein, secondaire gris bordé, fantôme sans fond, danger en texte rouge.
fn paint(frame: Stateful<Div>, kind: ButtonKind, interactive: bool) -> Stateful<Div> {
    match kind {
        ButtonKind::Primary => frame
            .bg(theme::action_primary())
            .border_color(theme::transparent())
            .text_color(theme::text_on_solid())
            .when(interactive, |d| d.hover(|s| s.bg(theme::action_primary_hover())).active(|s| s.bg(theme::action_primary_active()))),
        ButtonKind::Secondary => frame
            .bg(theme::bg_hover())
            .border_color(theme::border_default())
            .text_color(theme::text_primary())
            .when(interactive, |d| d.hover(|s| s.bg(theme::bg_active())).active(|s| s.bg(theme::bg_active()).border_color(theme::border_strong()))),
        ButtonKind::Ghost => frame
            .border_color(theme::transparent())
            .text_color(theme::text_secondary())
            .when(interactive, |d| d.hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary())).active(|s| s.bg(theme::bg_active()))),
        ButtonKind::Danger => frame.border_color(theme::border_default()).text_color(Tone::Danger.text()).when(interactive, |d| {
            d.hover(|s| s.bg(Tone::Danger.subtle()).border_color(Tone::Danger.border()))
                .active(|s| s.bg(Tone::Danger.subtle()).border_color(Tone::Danger.solid()))
        }),
    }
}

/// La couleur du texte d'un bouton (pour une icône posée dedans).
fn button_fg(kind: ButtonKind) -> Rgba {
    match kind {
        ButtonKind::Primary => theme::text_on_solid(),
        ButtonKind::Secondary => theme::text_primary(),
        ButtonKind::Ghost => theme::text_secondary(),
        ButtonKind::Danger => Tone::Danger.text(),
    }
}

fn button_frame(id: impl Into<ElementId>, small: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(u(if small { 5. } else { sp::S3 }))
        .h(u(if small { size::CONTROL_SM } else { size::CONTROL }))
        .px(u(if small { sp::S4 } else { sp::S6 }))
        .rounded(u(if small { 5. } else { radius::MD }))
        .border_1()
        .text_size(u(if small { text::SM } else { text::CONTROL }))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .focus_visible(|s| s.border_color(theme::focus_ring()))
}

/// Un bouton, avec son raccourci affiché dans une touche. `small` : 28 px au lieu de 36.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, key: Option<&str>, small: bool) -> Stateful<Div> {
    let on_solid = matches!(kind, ButtonKind::Primary);
    paint(button_frame(id, small), kind, true)
        .cursor_pointer()
        .child(label.into())
        .when_some(key, |d, k| d.child(kbd_in_button(k, on_solid)))
}

/// Bouton avec icône devant le libellé.
pub fn button_icon(id: impl Into<ElementId>, icon_name: IconName, label: impl Into<SharedString>, kind: ButtonKind, small: bool) -> Stateful<Div> {
    paint(button_frame(id, small), kind, true)
        .cursor_pointer()
        .child(icon(icon_name, if small { 13. } else { 15. }, button_fg(kind)))
        .child(label.into())
}

/// Bouton inactif : même gabarit, pas de survol, pas de clic (ne pas lui
/// attacher de `on_click`).
pub fn button_disabled(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, small: bool) -> Stateful<Div> {
    paint(button_frame(id, small), kind, false).opacity(0.4).cursor_not_allowed().child(label.into())
}

/// Bouton occupé (une lecture, un envoi) : libellé et point qui pulse, sans clic.
pub fn button_busy(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind, small: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let fg = button_fg(kind);
    paint(button_frame(id.clone(), small), kind, false)
        .cursor_default()
        .child(pulse(id, div().size(u(6.)).rounded_full().bg(fg)))
        .child(label.into())
}

/// Bouton carré avec icône seule. L'infobulle est obligatoire : une icône
/// seule ne dit pas toujours ce qu'elle fait.
pub fn icon_button(id: impl Into<ElementId>, name: IconName, hint: impl Into<SharedString>) -> Stateful<Div> {
    icon_button_sized(id, name, hint, size::CONTROL_SM, 14.)
}

pub fn icon_button_sized(id: impl Into<ElementId>, name: IconName, hint: impl Into<SharedString>, box_size: f32, icon_size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(box_size))
        .rounded(u(radius::SM))
        .cursor_pointer()
        .group(HOVER)
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(tooltip(hint))
        .child(icon_hover(name, icon_size, theme::text_tertiary(), theme::text_primary()))
}

/// Cadre d'un bouton icône sans icône imposée (contenu libre : glyphes de fenêtre…).
pub fn icon_button_frame(id: impl Into<ElementId>, hint: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(size::CONTROL_SM))
        .rounded(u(radius::SM))
        .cursor_pointer()
        .group(HOVER)
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(tooltip(hint))
}

// ---------------------------------------------------------------------------
// Infobulle
// ---------------------------------------------------------------------------

/// Le contenu d'une infobulle : un texte court, et éventuellement des touches.
pub struct TooltipView {
    text: SharedString,
    keys: Vec<SharedString>,
}

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI place l'infobulle au pointeur : un petit décalage la dégage du curseur.
        div().pl(u(sp::S4)).pt(u(sp::S6)).child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .max_w(u(420.))
                .px(u(sp::S4))
                .py(u(5.))
                .rounded(u(5.))
                .bg(theme::tooltip_bg())
                .text_color(theme::tooltip_fg())
                .text_size(u(text::SM))
                .font_weight(FontWeight::MEDIUM)
                .line_height(relative(leading::NORMAL))
                .shadow(theme::shadow(2))
                // Le texte passe à la ligne plutôt que de pousser les touches hors de la bulle.
                .child(div().flex_1().min_w_0().child(self.text.clone()))
                .children(self.keys.iter().map(|k| {
                    div()
                        .flex_none()
                        .px(u(sp::S2))
                        .rounded(u(radius::XS))
                        .border_1()
                        .border_color(theme::tooltip_key_border())
                        .font_family(theme::font_mono())
                        .text_size(u(text::XXS))
                        .child(k.clone())
                })),
        )
    }
}

/// À passer à `.tooltip(...)` d'un élément qui a un id.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| TooltipView { text: text.clone(), keys: Vec::new() }).into()
}

/// Infobulle avec raccourci (« Nouvelle intention  Ctrl N »).
pub fn tooltip_keys(text: impl Into<SharedString>, keys: &[&str]) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    let keys: Vec<SharedString> = keys.iter().map(|k| SharedString::from(crate::platform::key_label(k).to_owned())).collect();
    move |_, cx| cx.new(|_| TooltipView { text: text.clone(), keys: keys.clone() }).into()
}

// ---------------------------------------------------------------------------
// Lignes, onglets, choix
// ---------------------------------------------------------------------------

/// Ce qui précède le libellé d'une ligne de liste.
pub enum Lead {
    None,
    Icon(IconName),
    Dot(Option<Tone>),
    /// Point qui pulse : quelque chose tourne.
    Running,
}

/// Ligne de liste unique (barre latérale, menu, palette) : la sélection reste
/// visible au survol, le pressé s'assombrit, le focus clavier se voit.
/// Renvoie un `Stateful<Div>` : le clic est à attacher par l'appelant.
pub fn list_row(id: impl Into<ElementId>, lead: Lead, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let fg = if selected { theme::text_primary() } else { theme::text_secondary() };
    let lead_el = match lead {
        Lead::None => None,
        Lead::Icon(name) => Some(icon_hover(name, 16., if selected { theme::text_primary() } else { theme::text_tertiary() }, theme::text_primary()).into_any_element()),
        Lead::Dot(tone) => Some(div().flex().items_center().justify_center().size(u(16.)).child(dot(tone, true)).into_any_element()),
        Lead::Running => Some(div().flex().items_center().justify_center().size(u(16.)).child(running_dot(id.clone(), true)).into_any_element()),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW))
        .px(u(sp::S4))
        .rounded(u(radius::MD))
        .cursor_pointer()
        .group(HOVER)
        .text_size(u(text::CONTROL))
        .text_color(fg)
        .relative()
        .when(selected, |d| d.bg(theme::bg_selected()).font_weight(FontWeight::MEDIUM).hover(|s| s.bg(theme::bg_selected())).child(notch()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary())))
        .active(|s| s.bg(theme::bg_active()))
        .children(lead_el)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// Le trait bleu au bord gauche d'une ligne sélectionnée (comme le rail du ZDS).
pub fn notch() -> Div {
    div().absolute().left(u(-sp::S3)).top(u(sp::S5)).bottom(u(sp::S5)).w(u(2.)).rounded_full().bg(theme::focus_ring())
}

/// Onglets soulignés (34 px, graisse medium : la largeur ne bouge pas à la sélection).
pub fn tabs(children: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div().flex().flex_none().items_end().gap(u(sp::S8)).border_b_1().border_color(theme::border_subtle()).children(children)
}

/// Un onglet : à placer dans [`tabs`], le clic est à attacher.
pub fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, count: Option<usize>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .h(u(size::CONTROL_LG))
        .border_b_2()
        .border_color(if on { theme::focus_ring() } else { theme::transparent() })
        .text_size(u(text::BASE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on { theme::text_primary() } else { theme::text_secondary() })
        .cursor_pointer()
        .hover(|s| s.text_color(theme::text_primary()))
        .child(label.into())
        .when_some(count, |d, n| d.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(n.to_string())))
}

/// Contrôle segmenté : un choix parmi quelques-uns.
pub fn segmented(children: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .flex()
        .flex_none()
        .p(u(sp::S1))
        .gap(u(sp::S1))
        .rounded(u(7.))
        .bg(theme::bg_inset())
        .border_1()
        .border_color(theme::border_subtle())
        .children(children)
}

/// Un segment : à placer dans [`segmented`], le clic est à attacher.
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(u(22.))
        .px(u(sp::S5))
        .rounded(u(5.))
        .text_size(u(text::SM))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .when(on, |d| d.bg(theme::bg_hover()).text_color(theme::text_primary()).border_1().border_color(theme::border_default()))
        .when(!on, |d| d.text_color(theme::text_secondary()).hover(|s| s.text_color(theme::text_primary())))
        .child(label.into())
}

/// Interrupteur marche/arrêt (30 × 18).
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(u(30.))
        .h(u(18.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { theme::action_primary() } else { theme::border_strong() })
        .hover(move |s| s.bg(if on { theme::action_primary_hover() } else { theme::text_disabled() }))
        .child(
            div()
                .absolute()
                .top(u(3.))
                .left(u(if on { 15. } else { 3. }))
                .size(u(12.))
                .rounded_full()
                .bg(if on { theme::text_on_solid() } else { theme::text_primary() }),
        )
}

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Une carte (surface surélevée).
pub fn card() -> Div {
    div().bg(theme::bg_raised()).border_1().border_color(theme::border_subtle()).rounded(u(radius::LG))
}

/// Carte bordée d'une teinte d'état (agent en cours, échec, attente).
/// La bordure dit l'état ; le fond reste neutre. Une carte qui attend prend l'ambre plein.
pub fn card_tone(tone: Tone) -> Div {
    let edge = if tone == Tone::Attention { tone.solid() } else { tone.border() };
    div().bg(theme::bg_raised()).border_1().border_color(edge).rounded(u(radius::LG))
}

/// Carte cliquable en entier : survol, pressé, sélection.
pub fn card_interactive(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .bg(theme::bg_raised())
        .border_1()
        .border_color(if selected { theme::focus_ring() } else { theme::border_subtle() })
        .rounded(u(radius::LG))
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::bg_selected()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_default())))
        .active(|s| s.bg(theme::bg_active()))
}

/// Surface en creux : code, pistes, cadres de saisie.
pub fn inset() -> Div {
    div().bg(theme::bg_inset()).border_1().border_color(theme::border_subtle()).rounded(u(radius::MD))
}

/// Un bandeau : icône teintée, titre, texte, actions à droite.
pub fn banner(tone: Tone, icon_name: IconName, title: impl Into<SharedString>, body: Option<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .min_h(u(48.))
        .py(u(sp::S4))
        .pl(u(sp::S6))
        .pr(u(sp::S4))
        .rounded(u(radius::LG))
        .border_1()
        .border_color(tone.border())
        .bg(tone.subtle())
        .child(icon(icon_name, 16., tone.text()))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(sp::S1))
                .child(div().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(title.into()))
                .when_some(body, |d, b| d.child(div().text_size(u(text::XS)).text_color(theme::text_secondary()).child(b))),
        )
}

/// Une rangée d'actions alignées à droite (boutons d'une décision, d'un bandeau).
pub fn actions(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div().flex().flex_none().flex_wrap().items_center().gap(u(sp::S4)).children(children)
}

/// Le cadre d'un champ de saisie : creux, bordure qui se renforce au survol,
/// anneau au focus. `focused` vient de l'appelant (le focus vit dans l'entrée).
pub fn input_frame(focused: bool, invalid: bool) -> Div {
    let border = if invalid {
        Tone::Danger.border()
    } else if focused {
        theme::focus_ring()
    } else {
        theme::border_subtle()
    };
    let border = if !focused && !invalid { theme::border_default() } else { border };
    div()
        .bg(theme::bg_inset())
        .border_1()
        .border_color(border)
        .rounded(u(radius::MD))
        .text_size(u(text::BASE))
        .when(!focused && !invalid, |d| d.hover(|s| s.border_color(theme::border_strong())))
}

/// Un champ complet : libellé au-dessus, aide ou erreur en dessous.
pub fn field(label_text: impl Into<SharedString>, input: impl IntoElement, help: Option<SharedString>, error: Option<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .min_w_0()
        .child(div().text_size(u(text::SM)).font_weight(FontWeight::MEDIUM).text_color(theme::text_secondary()).child(label_text.into()))
        .child(input)
        .when_some(error, |d, e| d.child(div().text_size(u(text::XS)).text_color(Tone::Danger.text()).child(e)))
        .when_some(help, |d, h| d.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(h)))
}

/// Une ligne de tableau ou de réglage (40 px, filet en bas, survol optionnel).
pub fn row() -> Div {
    div().flex().items_center().gap(u(sp::S5)).min_h(u(40.)).px(u(sp::S6)).border_b_1().border_color(theme::border_subtle())
}

/// En-tête de tableau : libellés en petites capitales.
pub fn table_header(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW_COMPACT))
        .px(u(sp::S6))
        .border_b_1()
        .border_color(theme::border_subtle())
        .text_size(u(text::XXS))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_tertiary())
        .children(children)
}

/// Un chiffre clé : libellé, valeur, détail.
pub fn stat_tile(label_text: impl Into<SharedString>, value: impl Into<SharedString>, detail: Option<SharedString>, tone: Option<Tone>) -> Div {
    card()
        .flex()
        .flex_col()
        .gap(u(sp::S2))
        .flex_1()
        .min_w(u(150.))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).truncate().child(label_text.into()))
        .child(
            div()
                .text_size(u(text::LG))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(theme::tabular())
                .line_height(relative(leading::TIGHT))
                .text_color(tone.map_or(theme::text_primary(), Tone::text))
                .child(value.into()),
        )
        .when_some(detail, |d, t| d.child(div().text_size(u(text::XS)).text_color(theme::text_secondary()).child(t)))
}

/// Libellé et valeur au-dessus d'une jauge ; la valeur prend la teinte du seuil.
pub fn meter_head(label_text: impl Into<SharedString>, value: impl Into<SharedString>, tone: Option<Tone>) -> Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(u(sp::S4))
        .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).truncate().child(label_text.into()))
        .child(
            div()
                .flex_none()
                .text_size(u(text::BASE))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(theme::tabular())
                .text_color(tone.map_or(theme::text_primary(), Tone::text))
                .child(value.into()),
        )
}

/// Un bloc gris qui tient la place pendant un chargement.
pub fn skeleton(width: Option<f32>, height: f32) -> Div {
    div()
        .h(u(height))
        .when_some(width, |d, w| d.w(u(w)))
        .when(width.is_none(), |d| d.w_full())
        .rounded(u(radius::SM))
        .bg(theme::bg_hover())
}

/// Quelques lignes grises qui pulsent doucement : « ça arrive ».
pub fn skeleton_lines(id: impl Into<ElementId>, lines: usize) -> impl IntoElement {
    let widths = [1.0_f32, 0.92, 0.75, 0.86, 0.6];
    pulse(
        id,
        div().flex().flex_col().gap(u(sp::S4)).children((0..lines).map(|i| {
            div().h(u(10.)).w(relative(widths[i % widths.len()])).rounded(u(radius::SM)).bg(theme::bg_hover())
        })),
    )
}

/// ZEmpty : un état vide qui dit quoi faire, sans dramatiser.
pub fn empty_state(icon_name: IconName, tone: Option<Tone>, title: &str, body: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(sp::S6))
        .min_h(u(220.))
        .p(u(sp::S10))
        .rounded(u(radius::LG))
        .border_1()
        .border_dashed()
        .border_color(theme::border_default())
        .child(tile(icon_name, 40., 20., tone))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(sp::S2))
                .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
                .child(div().max_w(u(420.)).text_size(u(text::SM)).text_color(theme::text_secondary()).text_center().child(body.to_owned())),
        )
}

/// Titre de section, avec un compteur discret.
pub fn section_title(title: &str, count: Option<usize>) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(u(sp::S4))
        .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
        .when_some(count, |d, n| d.child(div().text_size(u(text::SM)).text_color(theme::text_tertiary()).child(n.to_string())))
}

/// Texte à chasse fixe, discret (identifiants, chemins, commandes).
pub fn mono(t: impl Into<SharedString>) -> Div {
    div().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(theme::text_tertiary()).child(t.into())
}

/// Un bloc de code : creux, mono, retour à la ligne.
pub fn code_block(t: impl Into<SharedString>) -> Div {
    inset()
        .px(u(sp::S6))
        .py(u(sp::S4))
        .font_family(theme::font_mono())
        .text_size(u(text::SM))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_code())
        .child(t.into())
}

/// Séparateur vertical.
pub fn vdivider() -> Div {
    div().w(u(1.)).flex_none().self_stretch().bg(theme::border_subtle())
}

/// Séparateur horizontal.
pub fn hdivider() -> Div {
    div().h(u(1.)).flex_none().w_full().bg(theme::border_subtle())
}

// ---------------------------------------------------------------------------
// Défilement
// ---------------------------------------------------------------------------

/// Une zone qui défile verticalement, avec sa barre (discrète, visible au
/// défilement). `content` doit avoir un id ; `handle` vit dans l'état de l'appelant.
/// Le conteneur renvoyé prend la place disponible (`flex_1`, `min_h_0`).
pub fn scroll_y(id: impl Into<ElementId>, handle: &ScrollHandle, content: Stateful<Div>) -> Div {
    let id: ElementId = id.into();
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(content.track_scroll(handle).overflow_y_scroll().size_full())
        .child(div().absolute().inset_0().child(Scrollbar::vertical(handle).id(id).mode(ScrollbarMode::Scrolling).viewport_from_layout()))
}

// ---------------------------------------------------------------------------
// Mouvement
// ---------------------------------------------------------------------------

/// Fait pulser un élément (opacité 0,4 ↔ 1), sans redessiner plus de 24 fois
/// par seconde ; immobile si le système demande de réduire les animations.
pub fn pulse<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, el: E) -> impl IntoElement {
    // « Réduire les animations » (Réglages) : l'élément reste net et immobile.
    if reduce_motion() {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(1600)).repeat().with_easing(pulsating_between(0.35, 1.0)).with_max_fps(24.),
        |el, t| el.opacity(t),
    )
    .into_any_element()
}

/// Apparition douce (fondu de 0 à 1) d'un calque : palette, menu, toast.
pub fn fade_in<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, el: E) -> impl IntoElement {
    el.with_animation(id, Animation::new(Duration::from_millis(theme::motion::FAST)), |el, t| el.opacity(t))
}

/// Point « en cours » : l'anneau de [`dot`] qui pulse.
pub fn running_dot(id: impl Into<ElementId>, small: bool) -> impl IntoElement {
    let s = if small { 6. } else { 8. };
    pulse(
        id,
        div().flex_none().size(u(s + 1.)).rounded_full().border(u(if small { 1.5 } else { 2. })).border_color(Tone::Running.solid()),
    )
}

// ---------------------------------------------------------------------------
// Pastilles, étiquettes, états
// ---------------------------------------------------------------------------

/// ZPill : une teinte, une forme, un mot.
pub fn pill(t: impl Into<SharedString>, tone: Option<Tone>, small: bool) -> Div {
    let (bg, fg) = match tone {
        Some(t) => (t.subtle(), t.text()),
        None => (Tone::Neutral.subtle(), Tone::Neutral.text()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(if small { sp::S2 + 1. } else { sp::S3 }))
        .h(u(if small { 18. } else { 20. }))
        .pl(u(if small { sp::S3 } else { 7. }))
        .pr(u(if small { 7. } else { sp::S4 }))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_size(u(if small { text::XS } else { 11.5 }))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .child(dot_text(tone.unwrap_or(Tone::Neutral)))
        .child(t.into())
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
        DecisionKind::Stuck => (IconName::Stop, Tone::Danger),
        DecisionKind::Quota => (IconName::Gauge, Tone::Attention),
        DecisionKind::Plan => (IconName::Play, Tone::Attention),
        DecisionKind::Delivery => (IconName::Check, Tone::Success),
    }
}

/// ZGates : build, tests, format, revue, approbation, fusion.
pub fn gates(g: &Gates, small: bool) -> Div {
    let s = if small { 14. } else { 18. };
    div().flex().flex_none().gap(u(3.)).children(GateKind::ALL.map(|kind| {
        let cell = div()
            .flex()
            .items_center()
            .justify_center()
            .size(u(s))
            .rounded(u(if small { radius::XS } else { 4. }))
            .border_1()
            .font_family(theme::font_mono())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(u(if small { 8.5 } else { 10. }))
            .line_height(relative(1.))
            .child(kind.letter().to_string());
        match g.get(kind) {
            GateState::Pending => cell.border_dashed().border_color(theme::border_default()).text_color(theme::text_tertiary()),
            GateState::Running => cell.bg(Tone::Running.subtle()).border_color(Tone::Running.border()).text_color(Tone::Running.text()),
            GateState::Passed => cell.bg(Tone::Success.subtle()).border_color(theme::transparent()).text_color(Tone::Success.text()),
            GateState::Failed => cell.bg(Tone::Danger.subtle()).border_color(Tone::Danger.border()).text_color(Tone::Danger.text()),
            GateState::Waiting => cell.bg(Tone::Attention.subtle()).border_color(Tone::Attention.border()).text_color(Tone::Attention.text()),
        }
    }))
}

/// ZTag : une étiquette qui informe. Tronquée si la place manque.
pub fn tag(t: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(5.))
        .h(u(22.))
        .px(u(7.))
        .rounded(u(radius::SM))
        .border_1()
        .border_color(theme::border_subtle())
        .text_color(theme::text_secondary())
        .text_size(u(text::XS))
        .line_height(relative(1.))
        .whitespace_nowrap()
        .min_w_0()
        .overflow_hidden()
        .child(div().truncate().child(t.into()))
}

/// Marque d'identité d'un agent (Claude, Codex, Atlas Editor) : petite étiquette teintée.
pub fn identity_mark(who: Identity, t: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(u(18.))
        .px(u(sp::S3))
        .rounded(u(radius::XS))
        .border_1()
        .border_color(who.border())
        .bg(who.bg())
        .text_color(who.fg())
        .text_size(u(text::XXS))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .child(t.into())
}

/// Nom de groupe de survol : un conteneur marqué `.group(HOVER)` fait changer
/// la couleur des icônes créées par [`icon_hover`] quand on le survole.
pub const HOVER: &str = "zyvro-hover";

/// ZIcon : une icône en trait. GPUI ne transmet pas la couleur du texte aux
/// SVG : elle est donc toujours explicite.
pub fn icon(name: IconName, s: f32, color: Rgba) -> Svg {
    svg().path(icon_path(name, s)).size(u(s)).flex_none().text_color(color)
}

/// Icône qui prend `hover` quand son conteneur `.group(HOVER)` est survolé.
pub fn icon_hover(name: IconName, s: f32, color: Rgba, hover: Rgba) -> Svg {
    icon(name, s, color).group_hover(HOVER, move |st| st.text_color(hover))
}

/// Le logo Atlas Editor (le dégradé de marque n'existe que là).
pub fn logo(s: f32) -> impl IntoElement {
    img(LOGO_PATH).size(u(s)).flex_none()
}

/// Une touche de clavier.
pub fn kbd(label_text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(18.))
        .min_w(u(18.))
        .px(u(sp::S2))
        .rounded(u(radius::SM))
        .border_1()
        .border_b_2()
        .border_color(theme::border_default())
        .bg(theme::bg_raised())
        .text_color(theme::text_secondary())
        .font_family(theme::font_mono())
        .text_size(u(text::XXS))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .child(SharedString::from(crate::platform::key_label(&label_text.into()).to_owned()))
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
pub fn kbd_in_button(label_text: &str, on_solid: bool) -> Div {
    // Dans un bouton, la touche se fait discrète : trait fin, pas de relief.
    let (edge, color) = if on_solid { (theme::border_on_solid(), theme::text_on_solid()) } else { (theme::border_default(), theme::text_tertiary()) };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(16.))
        .min_w(u(16.))
        .px(u(3.))
        .ml(u(sp::S1))
        .mr(u(-3.))
        .rounded(u(radius::SM))
        .border_1()
        .border_color(edge)
        .text_color(color)
        .font_family(theme::font_mono())
        .text_size(u(10.))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .child(keys_line(label_text))
}

/// « Ctrl N » tel qu'on l'écrit sur ce système : « ⌘N » sur Mac.
pub fn keys_line(text: &str) -> String {
    let keys: Vec<&str> = text.split(' ').map(crate::platform::key_label).collect();
    keys.join(if cfg!(target_os = "macos") { "" } else { " " })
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
        Some(Tone::Danger) => div().flex_none().size(u(s)).rounded(u(1.5)).bg(Tone::Danger.solid()).into_any_element(),
        Some(Tone::Accent) => disc(s, Tone::Accent.text()).into_any_element(),
        Some(tone) => disc(s, tone.solid()).into_any_element(),
        None => disc(s, Tone::Neutral.solid()).into_any_element(),
    }
}

/// Le repère d'une pastille : la forme de l'état, dans la couleur de son texte.
fn dot_text(tone: Tone) -> gpui_kit::AnyElement {
    let fg = tone.text();
    match tone {
        Tone::Running => div().flex_none().size(u(7.)).rounded_full().border(u(1.5)).border_color(fg).into_any_element(),
        Tone::Attention => shape(Shape::Diamond, 7., fg).into_any_element(),
        Tone::Drift => shape(Shape::Triangle, 7., fg).into_any_element(),
        Tone::Danger => div().flex_none().size(u(6.)).rounded(u(1.)).bg(fg).into_any_element(),
        _ => disc(6., fg).into_any_element(),
    }
}

fn disc(s: f32, color: Rgba) -> Div {
    div().flex_none().size(u(s)).rounded_full().bg(color)
}

fn shape(sh: Shape, s: f32, color: Rgba) -> Svg {
    svg().path(shape_path(sh)).size(u(s)).flex_none().text_color(color)
}

/// Compteur ambre : n'apparaît que si quelqu'un est attendu.
pub fn badge(count: u32) -> Div {
    badge_tone(count, Tone::Attention)
}

/// Compteur d'une autre teinte : neutre (un simple nombre), danger (des échecs).
pub fn badge_tone(count: u32, tone: Tone) -> Div {
    let (bg, fg) = match tone {
        Tone::Attention => (Tone::Attention.solid(), theme::text_on_attention()),
        Tone::Neutral => (theme::bg_active(), theme::text_secondary()),
        t => (t.solid(), theme::text_on_solid()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(u(16.))
        .min_w(u(16.))
        .px(u(sp::S2))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_size(u(text::XXS))
        .font_weight(FontWeight::BOLD)
        .font_features(theme::tabular())
        .line_height(relative(1.))
        .child(count.to_string())
}

/// Jauge : neutre sous le seuil, colorée au-delà ; un repère marque le seuil.
/// `width` : `None` pour prendre toute la largeur.
pub fn meter(percent: u8, tone: Option<Tone>, width: f32, threshold: f32) -> Div {
    meter_sized(percent, tone, Some(width), threshold, false)
}

pub fn meter_sized(percent: u8, tone: Option<Tone>, width: Option<f32>, threshold: f32, large: bool) -> Div {
    let fill = tone.map_or(theme::text_tertiary(), Tone::solid);
    let h = if large { 6. } else { 4. };
    div()
        .relative()
        .flex_none()
        .when_some(width, |d, w| d.w(u(w)))
        .when(width.is_none(), |d| d.w_full())
        .h(u(h))
        .rounded_full()
        .bg(theme::border_subtle())
        .child(div().absolute().left_0().top_0().bottom_0().w(relative(f32::from(percent.min(100)) / 100.)).rounded_full().bg(fill))
        .when(threshold > 0. && threshold < 1., |d| {
            d.child(
                div()
                    .absolute()
                    .top(u(-3.))
                    .bottom(u(-3.))
                    .left(relative(threshold))
                    .ml(u(-1.))
                    .w(u(2.))
                    .rounded(u(1.))
                    .bg(theme::text_secondary()),
            )
        })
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
        .rounded(u(if tile_size >= 40. { 10. } else if tile_size >= 32. { radius::LG } else { radius::MD }))
        .bg(bg)
        .child(icon(name, icon_size, fg))
}

/// ZMark humain : des initiales sur l'ardoise.
pub fn avatar(initials: &str, s: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(s))
        .rounded_full()
        .bg(theme::identity_human())
        .text_color(theme::text_primary())
        .text_size(u(if s <= 20. { 9. } else { 10. }))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.))
        .child(initials.to_string())
}

/// Libellé de catégorie (`t-label`) : 11 px, demi-gras, en capitales, gris.
pub fn label(t: &str) -> Div {
    // GPUI n'a pas d'espacement de lettres : la graisse et les capitales portent le libellé.
    div().text_size(u(text::XS)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_tertiary()).child(t.to_uppercase())
}

/// Un titre (`t-heading`, `t-title`, chiffre clé) : Inter en demi-gras.
pub fn display(t: impl Into<SharedString>, size_px: f32) -> Div {
    div()
        .font_family(theme::FONT_DISPLAY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(u(size_px))
        .line_height(relative(leading::TIGHT))
        .text_color(theme::text_primary())
        .child(t.into())
}

// ---------------------------------------------------------------------------
// Mots et durées
// ---------------------------------------------------------------------------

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

/// Une durée, courte et stable : « 42 s », « 3 min 39 », « 1 h 05 ».
pub fn elapsed(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => {
            let (m, r) = (s / 60, s % 60);
            if r == 0 { format!("{m} min") } else { format!("{m} min {r:02}") }
        }
        _ => {
            let (h, m) = (s / 3600, (s % 3600) / 60);
            format!("{h} h {m:02}")
        }
    }
}

/// « 1 tâche », « 3 tâches » ; `plural(0, …)` donne « 0 tâche ».
pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {}", plural_word(n, word))
}

/// Le mot seul, accordé : « fusionnée » / « fusionnées ».
pub fn plural_word(n: usize, word: &str) -> String {
    if n > 1 && !word.ends_with('s') && !word.ends_with('x') { format!("{word}s") } else { word.to_owned() }
}

/// Première lettre en capitale (« terminée » → « Terminée »).
pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Une couleur du thème en Hsla (pour les API GPUI qui l'exigent).
pub fn hsla(c: Rgba) -> Hsla {
    Hsla::from(c)
}

// ---------------------------------------------------------------------------
// Sections repliables et cartes teintées cliquables (revue, avancement)
// ---------------------------------------------------------------------------

/// Chevron d'une section repliable : vers la droite fermée, vers le bas ouverte.
/// S'éclaire quand son conteneur `.group(HOVER)` est survolé.
pub fn chevron(open: bool) -> Svg {
    icon_hover(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::text_tertiary(), theme::text_primary())
}

/// En-tête cliquable d'une section repliable : chevron puis titre. L'appelant
/// ajoute à droite ce qui résume la section fermée, et attache le clic.
pub fn disclosure(id: impl Into<ElementId>, title: impl Into<SharedString>, open: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .min_h(u(size::ROW_TALL))
        .px(u(sp::S6))
        .rounded(u(radius::LG))
        .cursor_pointer()
        .group(HOVER)
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .child(chevron(open))
        .child(div().flex_none().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(title.into()))
}

/// Carte cliquable bordée d'une teinte d'état (tâche en cours, en échec,
/// qui t'attend) ; la sélection garde la même allure que [`card_interactive`].
pub fn card_interactive_tone(id: impl Into<ElementId>, selected: bool, tone: Option<Tone>) -> Stateful<Div> {
    let border = tone.map_or(theme::border_subtle(), Tone::border);
    let hover_border = tone.map_or(theme::border_default(), Tone::border);
    div()
        .id(id)
        .bg(theme::bg_raised())
        .border_1()
        .border_color(if selected { theme::focus_ring() } else { border })
        .rounded(u(radius::LG))
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::bg_selected()))
        .when(!selected, |d| d.hover(move |s| s.bg(theme::bg_hover()).border_color(hover_border)))
        .active(|s| s.bg(theme::bg_active()))
}

// ---------------------------------------------------------------------------
// Coque : lignes à deux niveaux, poignées, calques (chantier A)
// ---------------------------------------------------------------------------

/// Le repère d'une ligne : même rendu que dans [`list_row`].
fn lead_element(id: &ElementId, lead: Lead, selected: bool) -> Option<gpui_kit::AnyElement> {
    match lead {
        Lead::None => None,
        Lead::Icon(name) => Some(icon_hover(name, 16., if selected { theme::text_primary() } else { theme::text_tertiary() }, theme::text_primary()).into_any_element()),
        Lead::Dot(tone) => Some(div().flex().items_center().justify_center().size(u(16.)).child(dot(tone, true)).into_any_element()),
        Lead::Running => Some(div().flex().items_center().justify_center().size(u(16.)).child(running_dot(id.clone(), true)).into_any_element()),
    }
}

/// Ligne de liste à deux niveaux (titre, puis une ligne de détail) : même
/// gabarit et mêmes états que [`list_row`], sur 40 px. Le clic est à attacher.
pub fn list_row_detail(id: impl Into<ElementId>, lead: Lead, label: impl Into<SharedString>, detail: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let fg = if selected { theme::text_primary() } else { theme::text_secondary() };
    let lead_el = lead_element(&id, lead, selected);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW_TALL))
        .px(u(sp::S4))
        .rounded(u(radius::MD))
        .cursor_pointer()
        .group(HOVER)
        .text_color(fg)
        .relative()
        .when(selected, |d| d.bg(theme::bg_selected()).hover(|s| s.bg(theme::bg_selected())).child(notch()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary())))
        .active(|s| s.bg(theme::bg_active()))
        .children(lead_el)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_size(u(text::CONTROL)).line_height(relative(leading::TIGHT)).child(label.into()))
                .child(
                    div()
                        .truncate()
                        .text_size(u(text::XS))
                        .line_height(relative(leading::TIGHT))
                        .text_color(theme::text_tertiary())
                        .font_features(theme::tabular())
                        .child(detail.into()),
                ),
        )
}

/// Poignée de redimensionnement verticale (4 px), à placer en `absolute`
/// sur le bord d'un panneau ; le glisser est à attacher par l'appelant.
/// `active` : on est en train de la tirer.
pub fn resize_handle(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .w(u(sp::S2))
        .cursor_col_resize()
        .when(active, |d| d.bg(theme::focus_ring()))
        .when(!active, |d| d.hover(|s| s.bg(theme::border_strong())))
}

/// La poignée d'un bord horizontal (le haut d'un panneau du bas) : la tirer change sa hauteur.
pub fn resize_handle_h(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .left_0()
        .right_0()
        .h(u(sp::S2))
        .cursor_row_resize()
        .when(active, |d| d.bg(theme::focus_ring()))
        .when(!active, |d| d.hover(|s| s.bg(theme::border_strong())))
}

/// Bouton icône (24 px) dont l'infobulle montre aussi le raccourci.
pub fn icon_button_keys(id: impl Into<ElementId>, name: IconName, hint: impl Into<SharedString>, keys: &[&str]) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(size::CONTROL_SM))
        .rounded(u(radius::SM))
        .cursor_pointer()
        .group(HOVER)
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(tooltip_keys(hint, keys))
        .child(icon_hover(name, 14., theme::text_tertiary(), theme::text_primary()))
}

/// Surface d'un calque flottant (`.ui-popover`, `.ui-dialog`) : ombre et
/// trait d'un pixel ; rayon de 10 pour un menu, 12 pour un dialogue.
pub fn floating(level: u8) -> Div {
    div().bg(theme::bg_raised()).rounded(u(if level >= 3 { radius::XL } else { 10. })).shadow(theme::shadow(level))
}

/// Une touche de raccourci et son effet, pour un pied de calque (« ↑↓ parcourir »).
pub fn key_hint(keys: &[&str], t: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .child(kbd_group(keys))
        .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(t.into()))
}

// ---------------------------------------------------------------------------
// Écrans secondaires : méta, lignes de réglage, puces, états vides compacts
// ---------------------------------------------------------------------------

/// Texte d'appoint discret (méta d'une carte, légende, date).
pub fn meta(t: impl Into<SharedString>) -> Div {
    div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(t.into())
}

/// La couleur d'un fournisseur en pastille ronde (légendes, titres, lignes).
pub fn identity_swatch(who: Identity) -> Div {
    div().flex_none().size(u(8.)).rounded_full().bg(who.fg())
}

/// La colonne de gauche d'une ligne de réglage : libellé, puis une ligne d'aide.
/// Même largeur relative partout : les contrôles s'alignent d'une ligne à l'autre.
fn setting_label(label_text: SharedString, hint: Option<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S1))
        .flex_none()
        .w(relative(0.4))
        .min_w(u(200.))
        .child(div().text_size(u(text::BASE)).font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(label_text))
        .when_some(hint, |d, h| d.child(div().text_size(u(text::XS)).line_height(relative(leading::NORMAL)).text_color(theme::text_tertiary()).child(h)))
}

/// Ligne de réglage : libellé et aide à gauche, contrôle aligné à droite.
/// Passe à la ligne quand la place manque (zoom, fenêtre étroite).
pub fn setting_row(label_text: impl Into<SharedString>, hint: Option<SharedString>, control: impl IntoElement) -> Div {
    row()
        .flex_wrap()
        .gap(u(sp::S7))
        .py(u(sp::S5))
        .child(setting_label(label_text.into(), hint))
        .child(div().flex().flex_1().min_w(u(200.)).flex_wrap().items_center().justify_end().gap(u(sp::S4)).child(control))
}

/// Ligne d'information : libellé à gauche, valeur à droite qui passe à la ligne.
pub fn info_row(label_text: impl Into<SharedString>, value: impl IntoElement) -> Div {
    row()
        .flex_wrap()
        .items_start()
        .gap(u(sp::S7))
        .py(u(sp::S5))
        .child(setting_label(label_text.into(), None))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .flex_1()
                .min_w(u(200.))
                .text_size(u(text::BASE))
                .line_height(relative(leading::NORMAL))
                .text_color(theme::text_secondary())
                .child(value),
        )
}

/// Chemin, URL, commande : chasse fixe lisible, qui passe à la ligne.
pub fn path_text(t: impl Into<SharedString>) -> Div {
    div().font_family(theme::font_mono()).text_size(u(text::SM)).text_color(theme::text_code()).child(t.into())
}

/// Puce retirable (commande autorisée…) : le texte, puis un bouton croix.
/// `armed` : le retrait attend sa confirmation, la puce passe en teinte danger.
pub fn chip(armed: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S2))
        .h(u(size::CONTROL_SM))
        .pl(u(sp::S4))
        .pr(u(sp::S1))
        .rounded(u(radius::SM))
        .border_1()
        .border_color(if armed { Tone::Danger.border() } else { theme::border_default() })
        .bg(if armed { Tone::Danger.subtle() } else { theme::bg_inset() })
        .font_family(theme::font_mono())
        .text_size(u(text::SM))
        .text_color(if armed { Tone::Danger.text() } else { theme::text_code() })
        .whitespace_nowrap()
}

/// La croix d'une [`chip`] : 20 px pour tenir dans les 24 de la puce (bordure comprise).
pub fn chip_remove(id: impl Into<ElementId>, hint: impl Into<SharedString>) -> Stateful<Div> {
    icon_button_sized(id, IconName::Close, hint, 20., 12.)
}

/// État vide compact, sur une ligne : « aucun résultat », « rien dans l'heure ».
pub fn empty_inline(icon_name: IconName, t: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .rounded(u(radius::LG))
        .border_1()
        .border_dashed()
        .border_color(theme::border_default())
        .text_size(u(text::SM))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_secondary())
        .child(icon(icon_name, 16., theme::text_tertiary()))
        .child(div().flex_1().min_w_0().child(t.into()))
}

/// Une zone qui défile au-delà de `max_h` (px à 100 %), avec sa barre ; plus
/// courte, elle prend la hauteur de son contenu. `content` doit avoir un id.
pub fn scroll_y_max(id: impl Into<ElementId>, handle: &ScrollHandle, max_h: f32, content: Stateful<Div>) -> Div {
    let id: ElementId = id.into();
    div()
        .relative()
        .flex()
        .flex_col()
        .min_w_0()
        .child(content.track_scroll(handle).overflow_y_scroll().max_h(u(max_h)))
        .child(div().absolute().inset_0().child(Scrollbar::vertical(handle).id(id).mode(ScrollbarMode::Scrolling).viewport_from_layout()))
}

// ---------------------------------------------------------------------------
// Menus flottants (ajoutés avec le fil d'intention)
// ---------------------------------------------------------------------------

/// La surface d'un petit menu flottant (« … ») : à poser dans un `anchored()`
/// différé ; les entrées sont des [`menu_item`].
pub fn menu(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(u(200.)) // Assez pour « Annuler les fusions » sans retour à la ligne.
        .p(u(sp::S2))
        .rounded(u(10.))
        .bg(theme::bg_raised())
        .shadow(theme::shadow(2))
        .children(children)
}

/// Une entrée de menu : icône, libellé ; `danger` pour ce qui détruit. Le clic est à attacher.
pub fn menu_item(id: impl Into<ElementId>, icon_name: IconName, label_text: impl Into<SharedString>, danger: bool) -> Stateful<Div> {
    let fg = if danger { Tone::Danger.text() } else { theme::text_primary() };
    let icon_fg = if danger { Tone::Danger.text() } else { theme::text_secondary() };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(u(sp::S4))
        .h(u(size::CONTROL))
        .px(u(sp::S4))
        .rounded(u(5.))
        .cursor_pointer()
        .text_size(u(text::BASE))
        .text_color(fg)
        .whitespace_nowrap()
        .hover(move |s| s.bg(if danger { Tone::Danger.subtle() } else { theme::bg_hover() }))
        .active(|s| s.bg(theme::bg_active()))
        .child(icon(icon_name, 14., icon_fg))
        .child(label_text.into())
}

// ---------------------------------------------------------------------------
// Avancement et revue (chantier C) : marques, libellés de section, « Ton tour »
// ---------------------------------------------------------------------------

/// Le logo d'un fournisseur (Claude, OpenAI pour Codex) dans sa couleur de
/// marque ; l'étincelle pour Atlas Editor.
pub fn provider_logo(who: Identity, size: f32) -> gpui_kit::AnyElement {
    match who {
        Identity::Claude => svg().path(crate::assets::BRAND_CLAUDE).size(u(size)).flex_none().text_color(who.logo()).into_any_element(),
        Identity::Gpt => svg().path(crate::assets::BRAND_CODEX).size(u(size)).flex_none().text_color(who.logo()).into_any_element(),
        Identity::Atlas => icon(IconName::Sparkle, size, who.fg()).into_any_element(),
    }
}

/// La tuile de marque d'un fournisseur : son logo sur sa teinte.
pub fn brand_tile(who: Identity, tile_size: f32, glyph: f32) -> Div {
    let mark = provider_logo(who, glyph);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(tile_size))
        .rounded(u(if tile_size >= 32. {
            radius::LG
        } else if tile_size >= 24. {
            radius::MD
        } else {
            5.
        }))
        .border_1()
        .border_color(who.border())
        .bg(who.bg())
        .child(mark)
}

/// Un libellé de section en petites capitales, avec un détail discret à droite
/// (« À L'ÉTABLI      2 sessions »).
pub fn eyebrow(t: &str, detail: Option<String>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(sp::S4))
        .child(label(t))
        .when_some(detail, |d, t| d.child(div().text_size(u(text::XS)).text_color(theme::text_disabled()).font_features(theme::tabular()).child(t)))
}

/// Un numéro dans une petite pastille (les étapes d'« Ensuite »).
pub fn step_number(n: usize) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(sp::S8))
        .rounded(u(radius::SM))
        .bg(theme::bg_raised())
        .text_size(u(text::XS))
        .font_weight(FontWeight::MEDIUM)
        .font_features(theme::tabular())
        .text_color(theme::text_tertiary())
        .line_height(relative(1.))
        .child(n.to_string())
}

/// Le cadre d'une carte « Ton tour » (`.ui-card--attention`) : une décision
/// t'attend. Bordure ambre pleine, anneau intérieur ambre discret.
/// Le contenu est à ajouter par l'appelant (la carte est en colonne).
pub fn turn_card() -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme::bg_raised())
        .rounded(u(radius::LG))
        .border_1()
        .border_color(theme::turn_ring())
        .child(div().absolute().inset_0().rounded(u(radius::LG - 1.)).border_1().border_color(theme::attention_ring()))
}

/// L'en-tête d'une carte « Ton tour » : « TON TOUR · REVUE » en ambre.
pub fn turn_eyebrow(icon_name: IconName, kind: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .text_size(u(text::XS))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Tone::Attention.text())
        .child(icon(icon_name, 14., Tone::Attention.text()))
        .child(format!("TON TOUR · {}", kind.to_uppercase()))
}

/// Un bouton de décision pleine largeur : le libellé à gauche, la touche à
/// droite (colonne d'actions d'une carte « Ton tour »).
pub fn turn_button(id: impl Into<ElementId>, label_text: impl Into<SharedString>, kind: ButtonKind, key: Option<&str>, check: bool) -> Stateful<Div> {
    let on_solid = matches!(kind, ButtonKind::Primary);
    paint(button_frame(id, false), kind, true)
        .w_full()
        .justify_between()
        .cursor_pointer()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .when(check, |d| d.child(icon(IconName::Check, 15., button_fg(kind))))
                .child(label_text.into()),
        )
        .when_some(key, |d, k| d.child(kbd_in_button(k, on_solid)))
}

// ---------------------------------------------------------------------------
// Écrans Atelier (chantier D) : copier d'un clic, animations réduites
// ---------------------------------------------------------------------------

static REDUCE_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Les animations continues (pulsations) sont coupées : réglage de l'Apparence.
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_reduce_motion(on: bool) {
    REDUCE_MOTION.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Groupe de survol d'un texte copiable : distinct de [`HOVER`], car il vit
/// souvent dans une carte cliquable qui a déjà le sien.
pub const COPY_HOVER: &str = "zyvro-copy";
/// Combien de temps « Copié » reste affiché.
const COPIED_D_FOR: Duration = Duration::from_millis(1400);
/// La dernière valeur copiée, et quand.
static COPIED_D: std::sync::Mutex<Option<(SharedString, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Cette valeur vient d'être copiée : « Copié » s'affiche à côté.
fn copied_recently(value: &SharedString) -> bool {
    COPIED_D.lock().ok().and_then(|c| c.clone()).is_some_and(|(v, at)| &v == value && at.elapsed() < COPIED_D_FOR)
}

/// Copie `value` dans le presse-papiers, et redessine à la fin du « Copié ».
pub fn copy_to_clipboard(value: SharedString, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(value.to_string()));
    if let Ok(mut c) = COPIED_D.lock() {
        *c = Some((value, std::time::Instant::now()));
    }
    window.refresh();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(COPIED_D_FOR + Duration::from_millis(50)).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// Un chemin, une commande, un identifiant qui se copie au clic : une petite
/// icône apparaît au survol, puis « Copié » confirme. Le clic ne remonte pas
/// à la carte qui le contient.
pub fn copyable(id: impl Into<ElementId>, value: impl Into<SharedString>, content: impl IntoElement) -> Stateful<Div> {
    let value: SharedString = value.into();
    let done = copied_recently(&value);
    let tip = if value.chars().count() > 60 { "Copier".to_owned() } else { format!("Copier « {value} »") };
    // L'icône et « Copié » flottent à droite du texte : ils ne lui prennent
    // pas de place quand on ne survole pas.
    let mark = div().absolute().top_0().bottom_0().left(relative(1.)).ml(u(sp::S2)).flex().items_center();
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .min_w_0()
        .cursor_pointer()
        .group(COPY_HOVER)
        .when(!done, |d| d.tooltip(tooltip(tip)))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            copy_to_clipboard(value.clone(), window, cx);
        })
        .child(div().min_w_0().child(content))
        .child(if done {
            mark.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(sp::S1))
                    .px(u(sp::S3))
                    .py(u(sp::S1))
                    .rounded(u(radius::SM))
                    .bg(theme::tooltip_bg())
                    .shadow(theme::shadow(2))
                    .whitespace_nowrap()
                    .text_size(u(text::XS))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.))
                    .text_color(Tone::Success.text())
                    .child(icon(IconName::Check, 12., Tone::Success.text()))
                    .child("Copié"),
            )
        } else {
            mark.child(icon(IconName::Copy, 12., theme::transparent()).group_hover(COPY_HOVER, |s| s.text_color(theme::text_tertiary())))
        })
}

/// Un identifiant (« T-12 », « K-3 ») en chasse fixe, qui se copie au clic.
pub fn copy_id(id_prefix: &str, value: impl Into<SharedString>) -> Stateful<Div> {
    let value: SharedString = value.into();
    copyable(ElementId::Name(format!("{id_prefix}-{value}").into()), value.clone(), mono(value))
}

/// Un chemin ou une commande lisible, en chasse fixe, qui se copie au clic.
pub fn copy_path(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Stateful<Div> {
    let value: SharedString = value.into();
    copyable(id, value.clone(), path_text(value))
}

// ---------------------------------------------------------------------------
// Fil d'intention (chantier B) : marques, pastilles d'état, boutons larges, copie
// ---------------------------------------------------------------------------

/// Le logo d'un fournisseur sur sa tuile ; `round` pour un médaillon
/// d'auteur dans le fil.
pub fn brand_mark(who: Identity, box_size: f32, icon_size: f32, round: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(box_size))
        .when(round, |d| d.rounded_full())
        .when(!round, |d| {
            d.rounded(u(if box_size >= 32. {
                radius::LG
            } else if box_size >= 24. {
                radius::MD
            } else {
                radius::SM
            }))
        })
        .border_1()
        .border_color(who.border())
        .bg(who.bg())
        .child(provider_logo(who, icon_size))
}

/// Le médaillon de l'humain : ses initiales sur l'ardoise.
pub fn avatar_initials(initials: &str, s: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(s))
        .rounded_full()
        .bg(theme::avatar_human_bg())
        .text_color(theme::avatar_human_fg())
        .text_size(u(text::XS))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.))
        .child(initials.to_string())
}

/// Ce qui précède le mot d'une pastille d'état.
pub enum PillLead {
    None,
    /// Un point plein (« en cours » est un anneau).
    Dot,
    Icon(IconName),
}

/// Pastille d'état (`.ui-pill`, 20 px) : une teinte, une forme, un mot.
pub fn state_pill(t: impl Into<SharedString>, tone: Option<Tone>, lead: PillLead) -> Div {
    let tone = tone.unwrap_or(Tone::Neutral);
    let fg = tone.text();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3))
        .h(u(20.))
        .pl(u(7.))
        .pr(u(sp::S4))
        .rounded_full()
        .bg(tone.subtle())
        .text_color(fg)
        .text_size(u(11.5))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .whitespace_nowrap()
        .map(|d| match lead {
            PillLead::None => d,
            PillLead::Dot => d.child(dot_text(tone)),
            PillLead::Icon(name) => d.child(icon(name, 12., fg)),
        })
        .child(t.into())
}

/// Le petit point qui sépare deux méta (« 1/3 fusionnée · 142 k jetons »).
pub fn meta_dot() -> Div {
    div().flex_none().size(u(3.)).rounded_full().bg(theme::text_disabled())
}

/// Bouton pleine largeur : icône et libellé à gauche, touche à droite (carte « Ton tour »).
pub fn button_wide(id: impl Into<ElementId>, icon_name: Option<IconName>, label_text: impl Into<SharedString>, kind: ButtonKind, key: Option<&str>) -> Stateful<Div> {
    let fg = button_fg(kind);
    paint(button_frame(id, false), kind, true)
        .w_full()
        .justify_between()
        .cursor_pointer()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .min_w_0()
                .children(icon_name.map(|n| icon(n, 15., fg)))
                .child(div().min_w_0().truncate().child(label_text.into())),
        )
        .when_some(key, |d, k| d.child(kbd_in_button(k, kind == ButtonKind::Primary)))
}

/// Petit bouton carré portant un glyphe (‹ ›) : survol, pressé ; l'infobulle
/// est à ajouter par l'appelant (obligatoire : un glyphe seul ne dit pas tout).
pub fn glyph_button(id: impl Into<ElementId>, glyph: &'static str, box_size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(box_size))
        .rounded(u(radius::SM))
        .cursor_pointer()
        .text_size(u(text::MD))
        .line_height(relative(1.))
        .text_color(theme::text_tertiary())
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.bg(theme::bg_active()))
        .child(glyph)
}

/// Combien de temps « Copié » reste affiché.
const COPY_FEEDBACK: Duration = Duration::from_millis(1600);

/// Le dernier élément copié (sa clé) et quand : un seul à la fois, comme le presse-papiers.
static COPIED: std::sync::Mutex<Option<(SharedString, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Copie un texte dans le presse-papiers ; l'élément `key` dit « Copié » un instant.
pub fn copy_text(key: SharedString, text: String, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    if let Ok(mut c) = COPIED.lock() {
        *c = Some((key, std::time::Instant::now()));
    }
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(COPY_FEEDBACK).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// L'élément `key` vient d'être copié.
pub fn just_copied(key: &str) -> bool {
    COPIED.lock().ok().and_then(|c| c.clone()).is_some_and(|(k, at)| k.as_ref() == key && at.elapsed() < COPY_FEEDBACK)
}

/// Le petit bouton « Copier » (qui dit « Copié » juste après), à montrer au survol.
pub fn copy_button(key: impl Into<SharedString>, text: String) -> Stateful<Div> {
    let key: SharedString = key.into();
    let done = just_copied(&key);
    let id = SharedString::from(format!("copy-{key}"));
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S2))
        .h(u(22.))
        .px(u(sp::S3))
        .rounded(u(radius::SM))
        .text_size(u(text::XS))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .cursor_pointer()
        .text_color(if done { Tone::Success.text() } else { theme::text_tertiary() })
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.bg(theme::bg_active()))
        .child(icon(if done { IconName::Check } else { IconName::Copy }, 12., if done { Tone::Success.text() } else { theme::text_tertiary() }))
        .child(if done { "Copié" } else { "Copier" })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            copy_text(key.clone(), text.clone(), cx);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durees_lisibles() {
        assert_eq!(elapsed(42_000), "42 s");
        assert_eq!(elapsed(180_000), "3 min");
        assert_eq!(elapsed(219_000), "3 min 39");
        assert_eq!(elapsed(3_900_000), "1 h 05");
    }

    #[test]
    fn accords() {
        assert_eq!(plural(1, "tâche"), "1 tâche");
        assert_eq!(plural(3, "tâche"), "3 tâches");
        assert_eq!(plural_word(2, "fusionnée"), "fusionnées");
        assert_eq!(capitalize("terminée"), "Terminée");
    }
}
