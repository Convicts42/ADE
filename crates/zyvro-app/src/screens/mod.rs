//! Les écrans, assemblés à partir des composants du design system et
//! alimentés par le moteur. Chacun suit la même mise en page :
//! un sur-titre en petites capitales (le projet), un titre (`t-heading`), un
//! résumé d'une ligne et ses actions à droite ; puis des sections titrées en
//! petites capitales, des cartes douces sans bordures et beaucoup d'air.

mod costs;
mod history;
mod knowledge;
mod roadmap;
mod settings;

pub(crate) use settings::SettingsTab;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Rgba, SharedString, div, relative};
use zyvro_core::Destination;
use zyvro_core::cost::{Provider, QUOTA_WARN_PERCENT, UsageLimit};
use zyvro_core::model::Level;
use zyvro_core::text::{format_duration, format_moment};

use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui;
use crate::workspace::Workspace;

/// Ce qu'un écran donne à son en-tête et à son corps.
pub(crate) struct Page {
    /// Le résumé d'une ligne sous le titre ; `None` : celui de la destination.
    pub(crate) summary: Option<String>,
    /// Les actions à droite du titre.
    pub(crate) actions: Vec<AnyElement>,
    pub(crate) body: AnyElement,
}

impl Page {
    pub(crate) fn new(body: impl IntoElement) -> Self {
        Self { summary: None, actions: Vec::new(), body: body.into_any_element() }
    }

    pub(crate) fn summary(mut self, s: impl Into<String>) -> Self {
        self.summary = Some(s.into());
        self
    }

    pub(crate) fn action(mut self, a: impl IntoElement) -> Self {
        self.actions.push(a.into_any_element());
        self
    }
}

/// Le bas de l'écran garde de l'air sous la dernière carte.
const SCREEN_BOTTOM: f32 = 72.;

impl Workspace {
    pub(crate) fn render_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let crate::workspace::View::Screen(dest) = self.view else { return div().into_any_element() };
        let page = match dest {
            Destination::Atelier => self.render_atelier(cx),
            Destination::Roadmap => self.render_roadmap(cx),
            Destination::Knowledge => self.render_knowledge(cx),
            Destination::Settings => self.render_settings(cx),
            Destination::Costs => self.render_costs(cx),
        };
        let project = self.engine.name();
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S11))
            .w_full()
            .min_h_full()
            .max_w(u(size::SCREEN))
            .mx_auto()
            .px(u(sp::S11))
            .pt(u(sp::S10))
            .pb(u(SCREEN_BOTTOM))
            .child(screen_header(&project, dest, page.summary.unwrap_or_else(|| dest.summary().to_owned()), page.actions))
            .child(page.body)
            .into_any_element()
    }
}

/// L'en-tête d'un écran : le projet en sur-titre, le titre (`t-heading`), ce qu'il
/// montre en une ligne, les actions à droite.
fn screen_header(project: &str, dest: Destination, summary: String, actions: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_end()
        .gap(u(sp::S7))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(u(320.))
                .child(ui::label(project))
                .child(ui::display(dest.label(), text::DISPLAY).mt(u(sp::S4)))
                .child(div().mt(u(sp::S5)).text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_tertiary()).child(summary)),
        )
        .when(!actions.is_empty(), |d| d.child(div().flex().flex_none().items_center().gap(u(sp::S4)).pb(u(sp::S1)).children(actions)))
}

// ---------------------------------------------------------------------------
// Pièces communes aux écrans
// ---------------------------------------------------------------------------

/// Le titre d'une section : petites capitales, teintées si quelqu'un est
/// attendu ; à droite, ce qui la résume (un compte, une aide).
pub(crate) fn eyebrow(title: &str, tone: Option<Tone>, aside: Option<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(sp::S6))
        .min_w_0()
        .child(ui::label(title).flex_none().when_some(tone, |d, t| d.text_color(t.text())))
        .when_some(aside, |d, a| d.child(div().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(a)))
}

/// Une section : son titre en capitales, puis son contenu.
pub(crate) fn section(title: &str, tone: Option<Tone>, aside: Option<SharedString>, body: impl IntoElement) -> Div {
    div().flex().flex_col().gap(u(sp::S5)).child(eyebrow(title, tone, aside)).child(body)
}

/// Un chiffre clé (ZKpi : 28 px, demi-gras), son libellé dessous et un détail discret.
pub(crate) fn big_figure(value: impl Into<SharedString>, label_text: impl Into<SharedString>, detail: Option<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(u(FIGURE_MIN_W))
        .gap(u(sp::S2))
        .child(ui::display(value, text::XL).font_features(theme::tabular()).whitespace_nowrap())
        .child(div().mt(u(sp::S2)).text_size(u(text::SM)).text_color(theme::text_secondary()).child(label_text.into()))
        .when_some(detail, |d, t| d.child(div().text_size(u(text::XS)).line_height(relative(leading::NORMAL)).text_color(theme::text_tertiary()).child(t)))
}

/// Un chiffre clé ne se serre pas sous cette largeur : quatre par ligne à
/// 100 %, deux au zoom.
const FIGURE_MIN_W: f32 = 180.;

/// Une rangée de grands chiffres, posée dans une carte.
pub(crate) fn figures(children: impl IntoIterator<Item = Div>) -> Div {
    ui::card().flex().flex_wrap().gap_x(u(sp::S10)).gap_y(u(sp::S8)).px(u(sp::S9)).py(u(sp::S8)).children(children)
}

/// La teinte d'une jauge de limite : grise sous le seuil, orange puis rouge.
pub(crate) fn level_tone(percent: u8) -> Option<Tone> {
    match Level::of(percent) {
        Level::Calm => None,
        Level::Warn => Some(Tone::Drift),
        Level::Critical => Some(Tone::Danger),
    }
}

/// Le repère du seuil sur une jauge, en fraction.
pub(crate) fn warn_mark() -> f32 {
    f32::from(QUOTA_WARN_PERCENT) / 100.
}

/// La couleur d'un fournisseur sur les jauges et les graphiques : argile
/// pour Claude, lin (un ivoire discret) pour Codex.
pub(crate) fn provider_ink(p: Provider) -> Rgba {
    match p {
        Provider::Claude => Identity::Claude.fg(),
        Provider::Codex => theme::text_secondary(),
    }
}

/// Une jauge (ZMeter) : un rail doux, un remplissage arrondi, le repère du seuil.
pub(crate) fn gauge(percent: u8, fill: Rgba, threshold: f32) -> Div {
    div()
        .relative()
        .w_full()
        .h(u(GAUGE_H))
        .rounded_full()
        .bg(theme::bg_active())
        .child(div().absolute().left_0().top_0().bottom_0().w(relative(f32::from(percent.min(100)) / 100.)).min_w(u(GAUGE_H)).rounded_full().bg(fill))
        .when(threshold > 0. && threshold < 1., |d| {
            d.child(div().absolute().top(u(-3.)).bottom(u(-3.)).left(relative(threshold)).w(u(2.)).rounded(u(1.)).bg(theme::text_tertiary()))
        })
}

/// Épaisseur d'une jauge.
const GAUGE_H: f32 = 6.;

/// Une limite d'abonnement en jauge : le même rendu sur Maintenant et sur Coûts.
/// `offset` (décalage de l'heure locale) : dit aussi le moment de la réinitialisation.
pub(crate) fn limit_meter(limit: &UsageLimit, now: u64, offset: Option<i32>) -> Div {
    let tone = if limit.exhausted() { Some(Tone::Danger) } else { level_tone(limit.percent) };
    let fill = tone.map_or_else(|| provider_ink(limit.provider), Tone::solid);
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S4))
        .min_w_0()
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(u(sp::S4))
                .child(div().truncate().text_size(u(text::SM)).text_color(theme::text_secondary()).child(format!("{} · {}", limit.provider.label(), limit.window_label())))
                .child(
                    div()
                        .flex_none()
                        .font_family(theme::font_mono())
                        .text_size(u(text::SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.map_or(theme::text_primary(), Tone::text))
                        .child(format!("{} %", limit.percent)),
                ),
        )
        .child(gauge(limit.percent, fill, warn_mark()))
        .when_some(limit.resets_at, |d, r| {
            let left = format_duration(r.saturating_sub(now));
            d.child(ui::meta(match offset {
                Some(o) => format!("Réinitialisée {}, dans {left}", format_moment(r, now, o)),
                None => format!("Réinitialisée dans {left}"),
            }))
        })
}

/// Une carte de lignes séparées par un filet de lumière (pas de bordure).
pub(crate) fn rows_card(rows: impl IntoIterator<Item = AnyElement>) -> Div {
    ui::card().flex().flex_col().px(u(sp::S8)).children(rows.into_iter().enumerate().map(|(i, r)| {
        div().when(i > 0, |d| d.border_t_1().border_color(theme::edge_light())).child(r)
    }))
}

/// La colonne de gauche d'une ligne de réglage : libellé, puis une ligne d'aide.
fn setting_label(label_text: SharedString, hint: Option<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S2))
        .flex_1()
        .min_w(u(SETTING_LABEL_MIN_W))
        .child(div().text_size(u(text::BASE)).font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(label_text))
        .when_some(hint, |d, h| d.child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_tertiary()).child(h)))
}

/// Sous cette largeur, un libellé de réglage passe au-dessus de son contrôle.
const SETTING_LABEL_MIN_W: f32 = 260.;

/// Ligne de réglage : libellé et aide à gauche, contrôle aligné à droite.
pub(crate) fn setting(label_text: impl Into<SharedString>, hint: Option<SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(u(sp::S10))
        .gap_y(u(sp::S4))
        .py(u(sp::S7))
        .child(setting_label(label_text.into(), hint))
        .child(div().flex().flex_none().max_w_full().flex_wrap().items_center().justify_end().gap(u(sp::S4)).child(control))
        .into_any_element()
}

/// Ligne d'information : libellé à gauche, valeur à droite qui passe à la ligne.
pub(crate) fn info(label_text: impl Into<SharedString>, value: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(u(sp::S10))
        .gap_y(u(sp::S3))
        .py(u(sp::S6))
        .child(div().w(u(INFO_LABEL_W)).flex_none().text_size(u(text::SM)).font_weight(FontWeight::MEDIUM).text_color(theme::text_secondary()).child(label_text.into()))
        .child(div().flex().flex_col().gap(u(sp::S2)).flex_1().min_w(u(280.)).text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(value))
        .into_any_element()
}

/// Colonne des libellés d'information : « Variables d’environnement » tient sur une ligne.
const INFO_LABEL_W: f32 = 200.;

/// Un état vide de section, calme : une icône, une phrase.
pub(crate) fn quiet(icon_name: zyvro_core::IconName, t: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S8))
        .py(u(sp::S6))
        .rounded(u(radius::LG))
        .bg(theme::bg_panel())
        .text_size(u(text::SM))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_tertiary())
        .child(ui::icon(icon_name, 16., theme::text_disabled()))
        .child(div().flex_1().min_w_0().child(t.into()))
}

/// Largeur d'une phrase d'état vide : deux ou trois lignes, centrées.
const EMPTY_TEXT_W: f32 = 460.;

/// L'état vide d'un écran entier (ZEmpty) : une tuile, un titre, ce qui viendra.
pub(crate) fn empty_page(icon_name: zyvro_core::IconName, title: &str, body: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S11))
        .py(u(sp::S12))
        .rounded(u(radius::LG))
        .border_1()
        .border_dashed()
        .border_color(theme::border_default())
        .child(ui::tile(icon_name, 40., 20., None))
        .child(ui::display(title.to_owned(), text::MD).mt(u(sp::S3)).text_center())
        .child(div().max_w(u(EMPTY_TEXT_W)).text_size(u(text::BASE)).line_height(relative(leading::RELAXED)).text_color(theme::text_tertiary()).text_center().child(body.to_owned()))
}

pub(crate) use crate::ui::{empty_state, mono};
// Gardé pour les écrans qui titrent encore leurs sections à l’ancienne.
#[allow(unused_imports)]
pub(crate) use crate::ui::section_title;
