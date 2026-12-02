//! Les décisions, dans le fil de leur intention ou dans « Maintenant » :
//! chacune sous la même forme — quoi, pourquoi, quel risque, puis des réponses
//! en un clic. Les touches ne s'affichent que sur la décision qui les reçoit
//! (la première ouverte du fil).

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Rgba, SharedString, Svg, div, relative};
use zyvro_core::IconName;
use zyvro_core::decision::{Decision, DecisionKind};

use crate::markdown;
use crate::screens::mono;
use crate::theme::{self, Tone, leading, radius, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Taille de l'icône d'une ligne d'événement.
pub(crate) const EVENT_ICON: f32 = 12.;
/// Retrait d'une ligne qui prolonge un événement : sous son texte, après l'icône.
pub(crate) const EVENT_TEXT_INDENT: f32 = EVENT_ICON + sp::S4;
/// Largeur minimale d'un fait : deux colonnes au plus dans un fil de 420 px.
const FACT_MIN_WIDTH: f32 = 180.;
/// Largeur minimale d'une réponse proposée (tuile de choix).
const CHOICE_MIN_WIDTH: f32 = 160.;
/// La tuile d'icône d'une carte de décision : la hauteur d'un contrôle.
const TILE: f32 = theme::size::CONTROL;
/// Un titre de tâche dans la méta ne mange pas la ligne.
const META_TITLE_MAX: f32 = 320.;

/// Une ligne d'événement : petite, discrète, une icône devant. Ce qui s'est
/// passé (décision tranchée, permissions, travail en cours), pas la conversation.
pub(crate) fn event_line(lead: impl IntoElement, content: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(sp::S4))
        .min_w_0()
        .text_size(u(text::SM))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_tertiary())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(u(EVENT_ICON))
                .h(u(text::SM * leading::NORMAL))
                .child(lead),
        )
        .child(div().flex_1().min_w_0().child(content))
}

/// L'icône d'une ligne d'événement.
pub(crate) fn event_icon(name: IconName, color: Rgba) -> Svg {
    ui::icon(name, EVENT_ICON, color)
}

impl Workspace {
    /// Une décision ouverte. `keys` : c'est elle qui reçoit les touches ; elle
    /// seule les affiche.
    pub(crate) fn decision_card(&self, d: &Decision, task_title: Option<String>, keys: bool, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let (icon, tone) = ui::decision_style(d.kind);
        let id = d.id;
        let key = |k: &Option<String>| k.clone().filter(|_| keys);

        // Qui demande, sur quelle tâche, depuis quand : en méta discrète.
        let meta = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(sp::S3))
            .text_size(u(text::XS))
            .text_color(theme::text_tertiary())
            .child(d.requested_by.label())
            .when_some(d.task, |row, task| {
                row.child("·")
                    .when_some(task_title.clone(), |row, title| row.child(div().max_w(u(META_TITLE_MAX)).truncate().text_color(theme::text_secondary()).child(title)))
                    .child(mono(task.to_string()).text_size(u(text::XXS)))
            })
            .child("·")
            .child(ui::ago(d.created_at, now));

        let header = div()
            .flex()
            .items_start()
            .gap(u(sp::S5))
            .min_w_0()
            .child(ui::tile(icon, TILE, 16., Some(tone)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(u(sp::S1))
                    .child(div().text_size(u(text::XS)).font_weight(FontWeight::SEMIBOLD).text_color(tone.text()).child(d.kind.label()))
                    .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(d.title.clone()))
                    .child(meta),
            );

        let body = d.body.clone().filter(|b| !b.trim().is_empty()).map(|body| {
            div()
                .text_size(u(text::SM))
                .line_height(relative(leading::RELAXED))
                .text_color(theme::text_secondary())
                .child(markdown::render(format!("{id}-body"), &body))
        });

        // Les faits : en grille qui s'adapte (une ou deux colonnes dans un fil étroit).
        let facts = (!d.facts.is_empty()).then(|| {
            div().flex().flex_wrap().gap_x(u(sp::S7)).gap_y(u(sp::S5)).children(d.facts.iter().map(|f| {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(u(FACT_MIN_WIDTH))
                    .gap(u(sp::S2))
                    .child(ui::label(&f.label))
                    .child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(f.text.clone()))
            }))
        });

        let command = d.command.as_ref().map(|c| ui::code_block(c.clone()));

        let choices = (!d.choices.is_empty()).then(|| {
            div().flex().flex_wrap().gap(u(sp::S4)).children(d.choices.iter().map(|c| {
                let answer = c.key.clone();
                div()
                    .id(SharedString::from(format!("{id}-{}", c.key)))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(u(CHOICE_MIN_WIDTH))
                    .gap(u(sp::S2))
                    .px(u(sp::S6))
                    .py(u(sp::S5))
                    .rounded(u(radius::LG))
                    .border_1()
                    .cursor_pointer()
                    .map(|b| {
                        if c.recommended {
                            b.border_color(theme::focus_ring()).bg(theme::bg_selected())
                        } else {
                            b.border_color(theme::border_subtle()).bg(theme::bg_raised()).hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_default()))
                        }
                    })
                    .active(|s| s.bg(theme::bg_active()))
                    .on_click(cx.listener(move |this, _, _, cx| this.resolve(id, &answer, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S4))
                            .when(keys, |h| h.child(ui::kbd(c.key.clone())))
                            .child(div().flex_1().min_w_0().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).child(c.label.clone()))
                            .when(c.recommended, |h| h.child(ui::pill("Recommandé", Some(Tone::Accent), true))),
                    )
                    .when(!c.text.is_empty(), |b| {
                        b.child(div().text_size(u(text::XS)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(c.text.clone()))
                    })
            }))
        });

        let task = d.task;
        let reviewable = matches!(d.kind, DecisionKind::Review | DecisionKind::Merge);
        let actions = ui::actions(d.actions.iter().map(|a| {
            let answer = a.id.clone();
            ui::button(SharedString::from(format!("{id}-{}", a.id)), a.label.clone(), ButtonKind::from(a.variant), key(&a.key).as_deref(), false)
                .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, task, w, cx)))
        }))
        .when_some(task.filter(|_| reviewable), |row, task| {
            row.child(
                ui::button(SharedString::from(format!("{id}-open")), "Voir le diff", ButtonKind::Ghost, keys.then_some("O"), false)
                    .on_click(cx.listener(move |this, _, w, cx| this.go_review(task, w, cx))),
            )
        });

        ui::card()
            .flex()
            .flex_col()
            .gap(u(sp::S6))
            .p(u(sp::S7))
            .when(keys, |c| c.border_color(theme::focus_ring()))
            .child(header)
            .children(body)
            .children(facts)
            .children(command)
            .children(choices)
            .when(!d.actions.is_empty() || reviewable, |c| c.child(actions))
            .into_any_element()
    }
}

/// Qui a tranché, en un mot.
pub(crate) fn resolver(by: &zyvro_core::Actor) -> String {
    match by {
        zyvro_core::Actor::Human => "toi".to_owned(),
        zyvro_core::Actor::System => "Zyvro".to_owned(),
        other => other.label(),
    }
}

/// Une décision tranchée, en une ligne discrète : la question et sa réponse.
pub(crate) fn resolved_line(d: &Decision, now: u64) -> AnyElement {
    let Some(r) = &d.resolution else { return div().into_any_element() };
    let (icon, tone) = ui::decision_style(d.kind);
    let expired = r.answer == zyvro_core::tools::EXPIRED;
    let answer = if expired { "sans objet".to_owned() } else { format!("→ {}", r.label) };
    let note = r.note.clone().filter(|_| r.by != zyvro_core::Actor::Human || !expired);
    event_line(
        event_icon(icon, if expired { theme::text_tertiary() } else { tone.text() }),
        div()
            .flex()
            .flex_wrap()
            .gap_x(u(sp::S3))
            .child(div().text_color(theme::text_secondary()).child(d.title.clone()))
            .child(div().text_color(if expired { theme::text_tertiary() } else { theme::text_primary() }).child(answer))
            .child(div().child(format!("· {}, {}", resolver(&r.by), ui::ago(r.at, now))))
            .when_some(note, |row, note| row.child(div().w_full().text_size(u(text::XS)).child(note))),
    )
    .into_any_element()
}
