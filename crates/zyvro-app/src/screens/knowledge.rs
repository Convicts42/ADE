//! La Mémoire : ce qui dure au-delà des intentions. Son histoire (ce qui a
//! été livré), son savoir (tes décisions et ce que les agents ont appris,
//! cherché comme les agents le cherchent) et sa carte.

use gpui_kit::base::input::{Input, InputState, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, Entity, FontWeight, ScrollHandle, SharedString, div, relative};
use zyvro_core::IconName;
use zyvro_core::knowledge::{self as kn, Knowledge, KnowledgeKind, ProjectMap};
use zyvro_engine::engine::now_ms;

use super::{Page, eyebrow, quiet};
use crate::actions as act;
use crate::knowledge_view::{Editor, Field, ProjectTab};
use crate::theme::{self, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Au-delà, l'écran montre les plus pertinentes ; les agents cherchent dans tout.
const SHOWN: usize = 100;
/// Hauteur au-delà de laquelle la carte défile (px à 100 %).
const MAP_MAX_H: f32 = 560.;
/// Largeur sous laquelle un champ passe à la ligne, sous ses voisins.
const FIELD_MIN_W: f32 = 240.;

fn kind_tone(kind: KnowledgeKind) -> Tone {
    match kind {
        KnowledgeKind::Decision => Tone::Attention,
        KnowledgeKind::Convention => Tone::Review,
        KnowledgeKind::Fact => Tone::Running,
        KnowledgeKind::Lesson => Tone::Drift,
    }
}

fn id_of(prefix: &str, k: &Knowledge) -> ElementId {
    ElementId::Name(format!("{prefix}-{}", k.id).into())
}

/// Le cadre d'un champ de saisie, avec son retrait intérieur.
fn frame(focused: bool) -> Div {
    ui::input_frame(focused, false).px(u(sp::S5)).py(u(sp::S3)).line_height(relative(leading::NORMAL))
}

/// Un champ de recherche : la loupe, le champ, et le raccourci qui y mène.
pub(super) fn search_field(input: &Entity<InputState>, focused: bool) -> Div {
    frame(focused)
        .flex()
        .items_center()
        .gap(u(sp::S4))
        .h(u(size::CONTROL_LG))
        .py_0()
        .child(ui::icon(IconName::Search, 15., if focused { theme::text_secondary() } else { theme::text_tertiary() }))
        .child(div().flex_1().min_w_0().child(Input::new(input)))
        .when(!focused, |d| d.child(ui::kbd_group(&["Ctrl", "F"])))
}

/// La carte du projet : ce que le manager et chaque session reçoivent à leur
/// lancement, pour ne pas réexplorer le dépôt.
fn map_view(map: Option<&ProjectMap>, scroll: Option<&ScrollHandle>, now: u64) -> impl IntoElement {
    match (map, scroll) {
        (Some(m), Some(handle)) => div()
            .flex()
            .flex_col()
            .gap(u(sp::S5))
            .child(eyebrow(
                &format!("Version {}", m.version),
                None,
                Some(format!("{} · {} · {} caractères", m.by.label(), ui::ago(m.at, now), m.text.chars().count()).into()),
            ))
            .child(
                ui::inset().overflow_hidden().child(ui::scroll_y_max(
                    "map-scrollbar",
                    handle,
                    MAP_MAX_H,
                    div()
                        .id("map-text")
                        .px(u(sp::S9))
                        .py(u(sp::S8))
                        .font_family(theme::font_mono())
                        .text_size(u(text::SM))
                        .line_height(relative(leading::RELAXED))
                        .text_color(theme::text_code())
                        .child(m.text.clone()),
                )),
            )
            .when_some(m.note.clone(), |d, note| {
                d.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(u(sp::S4))
                        .text_size(u(text::SM))
                        .line_height(relative(leading::NORMAL))
                        .text_color(theme::text_tertiary())
                        .child(div().flex_none().pt(u(3.)).child(ui::icon(IconName::Edit, 13., theme::text_disabled())))
                        .child(div().child(format!("Dernier changement : {note}"))),
                )
            })
            .into_any_element(),
        _ => quiet(IconName::Layers, "Pas encore écrite : le manager l’écrira après sa première exploration du dépôt.").into_any_element(),
    }
}

/// Les onglets de la Mémoire, avec ce que chacun contient ; le soulignement
/// bleu dit lequel est ouvert.
fn tabs(current: ProjectTab, counts: [usize; 2], cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let tab = |id: &'static str, tab: ProjectTab, label: &'static str, count: Option<usize>| {
        ui::tab(id, label, current == tab, count).on_click(cx.listener(move |this, _, w, cx| this.set_project_tab(tab, w, cx)))
    };
    div()
        .flex()
        .items_end()
        .gap(u(sp::S9))
        .border_b_1()
        .border_color(theme::edge_light())
        .child(tab("tab-history", ProjectTab::History, "Histoire", Some(counts[0])))
        .child(tab("tab-knowledge", ProjectTab::Knowledge, "Savoir", Some(counts[1])))
        .child(tab("tab-map", ProjectTab::Map, "Carte", None))
}

impl Workspace {
    pub(crate) fn render_knowledge(&mut self, cx: &mut Context<Self>) -> Page {
        let current = self.knowledge_view.as_ref().map_or(ProjectTab::History, |v| v.tab);
        let (finished, active, map) = self.engine.read(|s| {
            (zyvro_core::history::entries(s).len(), s.knowledge.iter().filter(|k| k.is_active()).count(), s.project_map.clone())
        });
        let (body, summary, action): (AnyElement, String, Option<AnyElement>) = match current {
            ProjectTab::History => (
                self.render_history(cx),
                format!("{} dans l’histoire : ce qui a été livré, jour après jour.", ui::plural(finished, "intention")),
                None,
            ),
            ProjectTab::Knowledge => (
                self.render_knowledge_list(cx),
                format!("{} : tes décisions et ce que les agents ont appris. Ils y cherchent comme toi.", ui::capitalize(&ui::plural(active, "entrée"))),
                Some(
                    ui::button_icon("kn-add", IconName::Plus, "Ajouter au savoir", ButtonKind::Primary, false)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.set_project_tab(ProjectTab::Knowledge, w, cx);
                            this.edit_knowledge(None, w, cx);
                        }))
                        .into_any_element(),
                ),
            ),
            ProjectTab::Map => {
                let scroll = self.knowledge_view.as_ref().map(|v| &v.map_scroll);
                let copy = map.as_ref().map(|m| {
                    let text: SharedString = m.text.clone().into();
                    ui::button_icon("map-copy", IconName::Copy, "Copier la carte", ButtonKind::Secondary, false)
                        .on_click(move |_, w, cx| ui::copy_to_clipboard(text.clone(), w, cx))
                        .into_any_element()
                });
                (
                    map_view(map.as_ref(), scroll, now_ms()).into_any_element(),
                    "La carte du dépôt, donnée d’office au manager et à chaque session ; les agents la tiennent à jour.".to_owned(),
                    copy,
                )
            }
        };
        let page = Page::new(div().flex().flex_col().gap(u(sp::S9)).child(tabs(current, [finished, active], cx)).child(body)).summary(summary);
        match action {
            Some(a) => page.action(a),
            None => page,
        }
    }

    fn render_knowledge_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let (query, show_retired, focused) = match &self.knowledge_view {
            Some(v) => (v.query.read(cx).value().to_string(), v.show_retired, v.focused),
            None => (String::new(), false, None),
        };
        let (entries, active, retired) = self.engine.read(|s| {
            let found: Vec<Knowledge> = kn::search(&s.knowledge, &query, 1, SHOWN, show_retired).into_iter().map(|(k, _)| k.clone()).collect();
            let active = s.knowledge.iter().filter(|k| k.is_active()).count();
            (found, active, s.knowledge.len() - active)
        });
        let searching = !query.trim().is_empty();
        let editing = self.knowledge_view.as_ref().and_then(|v| v.editor.as_ref()).map(|e| e.id);
        let retiring = self.knowledge_view.as_ref().and_then(|v| v.retiring.as_ref()).map(|(id, input, _)| (*id, input.clone()));

        let toolbar = self.knowledge_view.as_ref().map(|view| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(search_field(&view.query, focused == Some(Field::Query))))
                .when(retired > 0, |d| {
                    d.child(
                        ui::button(
                            "kn-retired",
                            if show_retired { "Masquer les retirées".to_owned() } else { format!("Voir les retirées ({retired})") },
                            ButtonKind::Ghost,
                            None,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_retired(cx))),
                    )
                })
        });

        let new_editor = match (editing, self.knowledge_view.as_ref().and_then(|v| v.editor.as_ref())) {
            (Some(None), Some(editor)) => Some(editor_card(editor, focused, cx)),
            _ => None,
        };
        let title = if searching { format!("Résultats pour « {} »", query.trim()) } else { "Décisions, conventions, faits, leçons".to_owned() };
        let count = if searching { entries.len() } else { active };
        let cards: Vec<AnyElement> = entries
            .iter()
            .map(|k| match (editing, self.knowledge_view.as_ref().and_then(|v| v.editor.as_ref())) {
                (Some(Some(id)), Some(editor)) if id == k.id => editor_card(editor, focused, cx).into_any_element(),
                _ => {
                    let reason = retiring.as_ref().filter(|(id, _)| *id == k.id).map(|(_, input)| input.clone());
                    entry_card(k, reason, focused == Some(Field::Reason), now, cx).into_any_element()
                }
            })
            .collect();
        let empty = cards.is_empty();

        div()
            .id("knowledge")
            .key_context("KnowledgeView")
            .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_knowledge_form(w, cx)))
            .flex()
            .flex_col()
            .gap(u(sp::S6))
            .children(toolbar)
            .child(div().pt(u(sp::S4)).child(eyebrow(&title, None, Some(ui::plural(count, "entrée").into()))))
            .children(new_editor)
            .when(empty, |d| {
                d.child(quiet(
                    if searching { IconName::Search } else { IconName::Book },
                    if searching {
                        "Rien de pertinent. Les agents chercheront de la même façon ; ce qui manque mérite peut-être d’être ajouté."
                    } else {
                        "Le savoir est vide. Tes réponses aux questions des agents et ce qu’ils apprennent s’accumuleront ici ; tu peux aussi ajouter une convention toi-même."
                    },
                ))
            })
            .children(cards)
            .when(!searching && active > SHOWN, |d| {
                let n = active - SHOWN;
                d.child(ui::meta(format!(
                    "{} plus {} : cherche-{}, comme les agents.",
                    ui::plural(n, "entrée"),
                    ui::plural_word(n, "ancienne"),
                    if n > 1 { "les" } else { "la" }
                )))
            })
            .into_any_element()
    }
}

/// Une étiquette du savoir : posée sur un aplat, sans bordure.
fn tag(t: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(u(20.))
        .px(u(sp::S3))
        .rounded(u(radius::SM))
        .bg(theme::bg_hover())
        .text_size(u(text::XS))
        .line_height(relative(1.))
        .text_color(theme::text_secondary())
        .child(format!("#{t}"))
}

/// Une entrée : ce qu'elle dit, d'où elle vient, ses corrections, et les
/// actions de l'humain.
fn entry_card(k: &Knowledge, retiring: Option<Entity<InputState>>, reason_focused: bool, now: u64, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let active = k.is_active();
    let mut origin = Vec::new();
    if let Some(src) = k.source {
        origin.push(format!("issue de la décision {src}"));
    }
    if let Some(task) = k.task {
        origin.push(format!("apprise pendant {task}"));
    }
    let id = k.id;
    let tone = kind_tone(k.kind);
    ui::card()
        .id(id_of("kn-card", k))
        .group(ui::HOVER)
        .flex()
        .flex_col()
        .gap(u(sp::S4))
        .px(u(sp::S8))
        .py(u(sp::S7))
        .when(!active, |c| c.opacity(0.6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .text_size(u(text::XS))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(tone.text()).child(k.kind.label().to_uppercase()))
                .child(div().text_color(theme::text_disabled()).child("·"))
                .child(div().text_color(theme::text_tertiary()).child(format!("{} · {}", k.by.label(), ui::ago(k.at, now))))
                .child(div().text_color(theme::text_disabled()).child("·"))
                .child(ui::copy_id("kn-id", k.id.to_string())),
        )
        .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(k.title.clone()))
        .child(div().max_w(u(size::READING)).text_size(u(text::BASE)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(k.body.clone()))
        .when(!k.tags.is_empty() || !origin.is_empty(), |c| {
            c.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(sp::S3))
                    .children(k.tags.iter().map(|t| tag(t)))
                    .when(!origin.is_empty(), |d| d.child(ui::meta(ui::capitalize(&origin.join(" · "))).ml(u(sp::S2)))),
            )
        })
        .when_some(k.revised.clone(), |c, (who, at, note)| {
            let when = format!("par {} {}", who.label(), ui::ago(at, now));
            c.child(ui::meta(if k.revisions > 1 {
                format!("Corrigée {} fois, la dernière {when} : {note}", k.revisions)
            } else {
                format!("Corrigée {when} : {note}")
            }))
        })
        .when_some(k.retired.clone(), |c, r| {
            let replaced = r.replaced_by.map_or_else(String::new, |other| format!(" · remplacée par {other}"));
            c.child(
                div()
                    .text_size(u(text::XS))
                    .text_color(Tone::Drift.text())
                    .child(format!("Retirée par {} {} : {}{replaced}", r.by.label(), ui::ago(r.at, now), r.reason)),
            )
        })
        .when(active && retiring.is_none(), |c| {
            c.child(
                ui::actions([
                    ui::button(id_of("kn-edit", k), "Corriger", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, w, cx| this.edit_knowledge(Some(id), w, cx))),
                    ui::button(id_of("kn-retire", k), "Retirer", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, w, cx| this.start_retiring(id, w, cx))),
                ])
                .ml(u(-sp::S5)),
            )
        })
        .when_some(retiring, |c, input| {
            c.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(u(sp::S4))
                    .pt(u(sp::S2))
                    .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::field("Raison du retrait", frame(reason_focused).child(Input::new(&input)), None, None)))
                    .child(
                        ui::actions([
                            ui::button(id_of("kn-retire-no", k), "Annuler", ButtonKind::Ghost, Some("Échap"), false)
                                .on_click(cx.listener(|this, _, w, cx| this.close_knowledge_form(w, cx))),
                            ui::button(id_of("kn-retire-ok", k), "Retirer", ButtonKind::Danger, Some("⏎"), false)
                                .on_click(cx.listener(|this, _, w, cx| this.confirm_retire(w, cx))),
                        ]),
                    ),
            )
        })
}

/// L'éditeur : nouvelle entrée (avec son type) ou correction d'une entrée.
fn editor_card(editor: &Editor, focused: Option<Field>, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let kinds = [KnowledgeKind::Convention, KnowledgeKind::Fact, KnowledgeKind::Lesson, KnowledgeKind::Decision];
    let heading = match editor.id {
        Some(id) => format!("Corriger {id}"),
        None => "Nouvelle entrée du savoir".to_owned(),
    };
    let kind_help = (editor.kind == KnowledgeKind::Decision).then(|| "Une décision t’engage : les agents la suivent, et seul toi pourras la changer.".into());
    ui::card()
        .flex()
        .flex_col()
        .gap(u(sp::S7))
        .px(u(sp::S8))
        .py(u(sp::S8))
        .shadow(theme::shadow(2))
        .child(ui::display(heading, text::LG))
        .when(editor.id.is_none(), |c| {
            c.child(ui::field(
                "Type",
                div().flex().child(ui::segmented(kinds.map(|kind| {
                    ui::segment(ElementId::Name(format!("kn-kind-{}", kind.label()).into()), kind.label(), editor.kind == kind)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_editor_kind(kind, cx)))
                }))),
                kind_help,
                None,
            ))
        })
        .child(ui::field("Titre", frame(focused == Some(Field::Title)).font_weight(FontWeight::MEDIUM).child(Input::new(&editor.title)), None, None))
        .child(ui::field("Détail", frame(focused == Some(Field::Body)).child(Textarea::new(&editor.body)), None, None))
        .child(ui::field(
            "Étiquettes",
            frame(focused == Some(Field::Tags)).child(Input::new(&editor.tags)),
            Some("Séparées par des virgules ; elles aident les agents à la retrouver.".into()),
            None,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::meta(crate::platform::keys_in_text("Entrée enregistre (Ctrl Entrée dans le détail) ; Échap annule."))))
                .child(ui::button("kn-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false).on_click(cx.listener(|this, _, w, cx| this.close_knowledge_form(w, cx))))
                .child(ui::button("kn-save", "Enregistrer", ButtonKind::Primary, None, false).on_click(cx.listener(|this, _, w, cx| this.save_knowledge(w, cx)))),
        )
}
