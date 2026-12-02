//! La Mémoire : ce qui dure au-delà des intentions. Son histoire (ce qui a
//! été livré), son savoir (tes décisions et ce que les agents ont appris,
//! cherché comme les agents le cherchent) et sa carte.

use gpui_kit::base::input::{Input, InputState, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, Entity, FontWeight, ScrollHandle, div, relative};
use zyvro_core::IconName;
use zyvro_core::knowledge::{self as kn, Knowledge, KnowledgeKind, ProjectMap};
use zyvro_engine::engine::now_ms;

use super::{mono, section_title};
use crate::actions as act;
use crate::knowledge_view::{Editor, Field, ProjectTab};
use crate::theme::{self, Tone, leading, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Au-delà, l'écran montre les plus pertinentes ; les agents cherchent dans tout.
const SHOWN: usize = 100;
/// Hauteur au-delà de laquelle la carte défile (px à 100 %).
const MAP_MAX_H: f32 = 520.;
/// Largeur sous laquelle un champ passe à la ligne, sous ses voisins.
const FIELD_MIN_W: f32 = 240.;

fn kind_tone(kind: KnowledgeKind) -> Tone {
    match kind {
        KnowledgeKind::Decision => Tone::Accent,
        KnowledgeKind::Convention => Tone::Review,
        KnowledgeKind::Fact => Tone::Neutral,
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

/// La carte du projet : ce que le manager et chaque session reçoivent à leur
/// lancement, pour ne pas réexplorer le dépôt.
fn map_view(map: Option<&ProjectMap>, scroll: Option<&ScrollHandle>, now: u64) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(u(sp::S6))
                .gap_y(u(sp::S1))
                .child(section_title("Carte du projet", None))
                .when_some(map, |d, m| d.child(ui::meta(format!("Version {} · {} · {}", m.version, m.by.label(), ui::ago(m.at, now))))),
        )
        .child(ui::meta("Donnée d’office au manager et à chaque session ; les agents la tiennent à jour."))
        .child(match (map, scroll) {
            (Some(m), Some(handle)) => div()
                .flex()
                .flex_col()
                .gap(u(sp::S4))
                .child(
                    ui::inset().overflow_hidden().child(ui::scroll_y_max(
                        "map-scrollbar",
                        handle,
                        MAP_MAX_H,
                        div()
                            .id("map-text")
                            .px(u(sp::S7))
                            .py(u(sp::S6))
                            .font_family(theme::font_mono())
                            .text_size(u(text::SM))
                            .line_height(relative(leading::RELAXED))
                            .text_color(theme::text_code())
                            .child(m.text.clone()),
                    )),
                )
                .when_some(m.note.clone(), |d, note| d.child(ui::meta(format!("Dernier changement : {note}"))))
                .into_any_element(),
            _ => ui::empty_inline(IconName::Layers, "Pas encore écrite : le manager l’écrira après sa première exploration du dépôt.").into_any_element(),
        })
}

/// Les onglets de la Mémoire, avec ce que chacun contient.
fn tabs(current: ProjectTab, counts: [usize; 2], cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let tab = |id: &'static str, tab: ProjectTab, label: &'static str, count: Option<usize>| {
        ui::tab(id, label, current == tab, count).on_click(cx.listener(move |this, _, w, cx| this.set_project_tab(tab, w, cx)))
    };
    ui::tabs([
        tab("tab-history", ProjectTab::History, "Histoire", Some(counts[0])),
        tab("tab-knowledge", ProjectTab::Knowledge, "Savoir", Some(counts[1])),
        tab("tab-map", ProjectTab::Map, "Carte", None),
    ])
}

impl Workspace {
    pub(crate) fn render_knowledge(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.knowledge_view.as_ref().map_or(ProjectTab::History, |v| v.tab);
        let (finished, active) = self.engine.read(|s| (zyvro_core::history::entries(s).len(), s.knowledge.iter().filter(|k| k.is_active()).count()));
        let body = match current {
            ProjectTab::History => self.render_history(cx),
            ProjectTab::Knowledge => self.render_knowledge_list(cx),
            ProjectTab::Map => {
                let map = self.engine.read(|s| s.project_map.clone());
                let scroll = self.knowledge_view.as_ref().map(|v| &v.map_scroll);
                map_view(map.as_ref(), scroll, now_ms()).into_any_element()
            }
        };
        div().flex().flex_col().gap(u(sp::S7)).child(tabs(current, [finished, active], cx)).child(body).into_any_element()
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
                .child(
                    frame(focused == Some(Field::Query))
                        .flex_1()
                        .min_w(u(FIELD_MIN_W))
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .child(ui::icon(IconName::Search, 14., theme::text_tertiary()))
                        .child(div().flex_1().min_w_0().child(Input::new(&view.query))),
                )
                .when(retired > 0, |d| {
                    d.child(
                        ui::button(
                            "kn-retired",
                            if show_retired { "Masquer les retirées".to_owned() } else { format!("Retirées ({retired})") },
                            ButtonKind::Ghost,
                            None,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_retired(cx))),
                    )
                })
                .child(
                    ui::button_icon("kn-add", IconName::Plus, "Ajouter", ButtonKind::Primary, false)
                        .on_click(cx.listener(|this, _, w, cx| this.edit_knowledge(None, w, cx))),
                )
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
            .gap(u(sp::S5))
            .children(toolbar)
            .child(div().pt(u(sp::S3)).child(section_title(&title, Some(count))))
            .children(new_editor)
            .when(empty, |d| {
                d.child(ui::empty_inline(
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
    ui::card()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .when(!active, |c| c.opacity(0.6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(ui::pill(k.kind.label(), Some(kind_tone(k.kind)), true))
                .child(div().flex_1().min_w_0().text_size(u(text::BASE)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(k.title.clone())),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S3))
                .children(k.tags.iter().map(|t| ui::tag(t.clone())))
                .child(ui::meta(format!("{} · {}", k.by.label(), ui::ago(k.at, now))))
                .child(mono(k.id.to_string())),
        )
        .child(div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(k.body.clone()))
        .when(!origin.is_empty(), |c| c.child(ui::meta(ui::capitalize(&origin.join(" · ")))))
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
                .pt(u(sp::S1)),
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
    let kind_help = (editor.kind == KnowledgeKind::Decision)
        .then(|| "Une décision t’engage : les agents la suivent, et seul toi pourras la changer.".into());
    ui::card()
        .flex()
        .flex_col()
        .gap(u(sp::S6))
        .px(u(sp::S7))
        .py(u(sp::S7))
        .border_color(theme::focus_ring())
        .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child(heading))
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
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::meta("Entrée enregistre (Ctrl Entrée dans le détail) ; Échap annule.")))
                .child(
                    ui::button("kn-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false)
                        .on_click(cx.listener(|this, _, w, cx| this.close_knowledge_form(w, cx))),
                )
                .child(
                    ui::button("kn-save", "Enregistrer", ButtonKind::Primary, None, false)
                        .on_click(cx.listener(|this, _, w, cx| this.save_knowledge(w, cx))),
                ),
        )
}
