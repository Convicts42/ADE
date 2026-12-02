//! L'espace Projet : ce qui dure au-delà des intentions. Son histoire (ce qui
//! a été livré), son savoir (tes décisions et ce que les agents ont appris,
//! cherché comme les agents le cherchent) et sa carte.

use gpui_kit::base::input::{Input, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, div, relative};
use zyvro_core::IconName;
use zyvro_core::knowledge::{self as kn, Knowledge, KnowledgeKind, ProjectMap};
use zyvro_engine::engine::now_ms;

use super::{mono, section_title};
use crate::actions as act;
use crate::knowledge_view::{Editor, Field, ProjectTab};
use crate::theme::{self, FONT_MONO, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Au-delà, l'écran montre les plus pertinentes ; les agents cherchent dans tout.
const SHOWN: usize = 100;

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

/// Le cadre d'un champ de saisie ; bleu quand il a le clavier.
fn field(focused: bool) -> Div {
    div()
        .px(u(10.))
        .py(u(6.))
        .rounded(u(6.))
        .bg(gpui_kit::rgb(0x0A0B0F))
        .border_1()
        .border_color(if focused { theme::focus_ring() } else { theme::border_default() })
        .text_size(u(12.5))
        .line_height(relative(1.5))
}

fn small(text: impl Into<String>) -> Div {
    div().text_size(u(11.)).text_color(theme::text_tertiary()).child(text.into())
}

/// La carte du projet : ce que le manager et chaque session reçoivent à leur
/// lancement, pour ne pas réexplorer le dépôt.
fn map_card(map: Option<&ProjectMap>, now: u64) -> impl IntoElement {
    ui::card()
        .flex()
        .flex_col()
        .gap(u(8.))
        .px(u(16.))
        .py(u(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::pill("Carte du projet", Some(Tone::Running), true))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(u(11.))
                        .text_color(theme::text_tertiary())
                        .child("Donnée d’office au manager et à chaque session ; les agents la tiennent à jour."),
                )
                .when_some(map, |d, m| d.child(small(format!("version {} · {} · {}", m.version, m.by.label(), ui::ago(m.at, now))))),
        )
        .child(match map {
            Some(m) => div()
                .font_family(FONT_MONO)
                .text_size(u(11.5))
                .line_height(relative(1.5))
                .text_color(theme::text_secondary())
                .child(m.text.clone())
                .when_some(m.note.clone(), |d, note| {
                    d.child(div().pt(u(6.)).font_family(theme::FONT_SANS).child(small(format!("Dernier changement : {note}"))))
                }),
            None => div()
                .text_size(u(12.))
                .text_color(theme::text_secondary())
                .child("Pas encore écrite : le manager l’écrira après sa première exploration du dépôt."),
        })
}

/// Les onglets de l'espace Projet, avec ce que chacun contient.
fn tabs(current: ProjectTab, counts: [usize; 2], map_version: Option<u32>, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let tab = |id: &'static str, tab: ProjectTab, label: &str, note: Option<String>| {
        let selected = current == tab;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(u(6.))
            .px(u(12.))
            .py(u(7.))
            .border_b_2()
            .border_color(if selected { theme::focus_ring() } else { gpui_kit::rgba(0x00000000) })
            .cursor_pointer()
            .text_size(u(13.))
            .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .text_color(if selected { theme::text_primary() } else { theme::text_secondary() })
            .hover(|h| h.text_color(theme::text_primary()))
            .child(label.to_owned())
            .when_some(note, |d, n| d.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(n)))
            .on_click(cx.listener(move |this, _, w, cx| this.set_project_tab(tab, w, cx)))
    };
    div()
        .flex()
        .gap(u(4.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(tab("tab-history", ProjectTab::History, "Histoire", Some(counts[0].to_string())))
        .child(tab("tab-knowledge", ProjectTab::Knowledge, "Savoir", Some(counts[1].to_string())))
        .child(tab("tab-map", ProjectTab::Map, "Carte", map_version.map(|v| format!("v{v}"))))
}

impl Workspace {
    pub(crate) fn render_knowledge(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.knowledge_view.as_ref().map_or(ProjectTab::History, |v| v.tab);
        let (finished, active, map_version) = self.engine.read(|s| {
            let finished = zyvro_core::history::entries(s).len();
            (finished, s.knowledge.iter().filter(|k| k.is_active()).count(), s.project_map.as_ref().map(|m| m.version))
        });
        let body = match current {
            ProjectTab::History => self.render_history(cx),
            ProjectTab::Knowledge => self.render_knowledge_list(cx),
            ProjectTab::Map => {
                let map = self.engine.read(|s| s.project_map.clone());
                map_card(map.as_ref(), now_ms()).into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(tabs(current, [finished, active], map_version, cx))
            .child(body)
            .into_any_element()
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
                .items_center()
                .gap(u(8.))
                .child(
                    field(focused == Some(Field::Query))
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .child(ui::icon(IconName::Search, 14., theme::text_tertiary()))
                        .child(div().flex_1().min_w_0().child(Input::new(&view.query))),
                )
                .child(
                    ui::button("kn-add", "Ajouter", ButtonKind::Primary, None, true)
                        .on_click(cx.listener(|this, _, w, cx| this.edit_knowledge(None, w, cx))),
                )
                .when(retired > 0, |d| {
                    d.child(
                        ui::button(
                            "kn-retired",
                            if show_retired { "Masquer les retirées".to_owned() } else { format!("Retirées ({retired})") },
                            ButtonKind::Ghost,
                            None,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_retired(cx))),
                    )
                })
        });

        let new_editor = match (editing, self.knowledge_view.as_ref().and_then(|v| v.editor.as_ref())) {
            (Some(None), Some(editor)) => Some(editor_card(editor, focused, cx)),
            _ => None,
        };
        let title = if searching {
            format!("Résultats pour « {} »", query.trim())
        } else {
            "Décisions, conventions, faits, leçons".to_owned()
        };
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
            .gap(u(10.))
            .child(section_title(&title, Some(count)))
            .children(toolbar)
            .children(new_editor)
            .when(empty, |d| {
                d.child(
                    div().py(u(18.)).text_size(u(12.)).text_color(theme::text_tertiary()).child(if searching {
                        "Rien de pertinent. Les agents chercheront de la même façon ; ce qui manque mérite peut-être d’être ajouté."
                    } else {
                        "Le savoir est vide. Tes réponses aux questions des agents et ce qu’ils apprennent s’accumuleront ici ; tu peux aussi ajouter une convention toi-même."
                    }),
                )
            })
            .children(cards)
            .when(!searching && active > SHOWN, |d| {
                d.child(small(format!("{} entrées plus anciennes : cherche-les, comme les agents.", active - SHOWN)))
            })
            .into_any_element()
    }
}

/// Une entrée : ce qu'elle dit, d'où elle vient, ses corrections, et les
/// actions de l'humain.
fn entry_card(
    k: &Knowledge,
    retiring: Option<gpui_kit::Entity<gpui_kit::base::input::InputState>>,
    reason_focused: bool,
    now: u64,
    cx: &Context<Workspace>,
) -> impl IntoElement + use<> {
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
        .gap(u(6.))
        .px(u(16.))
        .py(u(12.))
        .when(!active, |c| c.opacity(0.6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::pill(k.kind.label(), Some(kind_tone(k.kind)), true))
                .child(div().flex_1().min_w_0().truncate().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(k.title.clone()))
                .children(k.tags.iter().map(|t| ui::tag(t.clone())))
                .child(small(format!("{} · {}", k.by.label(), ui::ago(k.at, now))))
                .child(mono(k.id.to_string())),
        )
        .child(div().text_size(u(12.)).line_height(relative(1.55)).text_color(theme::text_secondary()).child(k.body.clone()))
        .when(!origin.is_empty(), |c| c.child(small(capitalize(&origin.join(" · ")))))
        .when_some(k.revised.clone(), |c, (who, at, note)| {
            let when = format!("par {} {}", who.label(), ui::ago(at, now));
            c.child(small(if k.revisions > 1 {
                format!("Corrigée {} fois, la dernière {when} : {note}", k.revisions)
            } else {
                format!("Corrigée {when} : {note}")
            }))
        })
        .when_some(k.retired.clone(), |c, r| {
            let replaced = r.replaced_by.map_or_else(String::new, |other| format!(" · remplacée par {other}"));
            c.child(
                div()
                    .text_size(u(11.5))
                    .text_color(Tone::Drift.text())
                    .child(format!("Retirée par {} {} : {}{replaced}", r.by.label(), ui::ago(r.at, now), r.reason)),
            )
        })
        .when(active && retiring.is_none(), |c| {
            c.child(
                div()
                    .flex()
                    .gap(u(6.))
                    .pt(u(2.))
                    .child(
                        ui::button(id_of("kn-edit", k), "Corriger", ButtonKind::Ghost, None, true)
                            .on_click(cx.listener(move |this, _, w, cx| this.edit_knowledge(Some(id), w, cx))),
                    )
                    .child(
                        ui::button(id_of("kn-retire", k), "Retirer", ButtonKind::Ghost, None, true)
                            .on_click(cx.listener(move |this, _, w, cx| this.start_retiring(id, w, cx))),
                    ),
            )
        })
        .when_some(retiring, |c, input| {
            c.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .pt(u(4.))
                    .child(field(reason_focused).flex_1().child(Input::new(&input)))
                    .child(
                        ui::button(id_of("kn-retire-ok", k), "Retirer", ButtonKind::Danger, Some("⏎"), true)
                            .on_click(cx.listener(|this, _, w, cx| this.confirm_retire(w, cx))),
                    )
                    .child(
                        ui::button(id_of("kn-retire-no", k), "Annuler", ButtonKind::Ghost, Some("Échap"), true)
                            .on_click(cx.listener(|this, _, w, cx| this.close_knowledge_form(w, cx))),
                    ),
            )
        })
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// L'éditeur : nouvelle entrée (avec son type) ou correction d'une entrée.
fn editor_card(editor: &Editor, focused: Option<Field>, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let kinds = [KnowledgeKind::Convention, KnowledgeKind::Fact, KnowledgeKind::Lesson, KnowledgeKind::Decision];
    let heading = match editor.id {
        Some(id) => format!("Corriger {id}"),
        None => "Nouvelle entrée du savoir".to_owned(),
    };
    ui::card()
        .flex()
        .flex_col()
        .gap(u(10.))
        .px(u(16.))
        .py(u(14.))
        .border_color(theme::focus_ring())
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(heading))
                .when(editor.id.is_none(), |d| {
                    d.child(div().flex_1()).children(kinds.into_iter().map(|kind| {
                        let selected = editor.kind == kind;
                        div()
                            .id(ElementId::Name(format!("kn-kind-{}", kind.label()).into()))
                            .cursor_pointer()
                            .child(ui::pill(kind.label(), selected.then(|| kind_tone(kind)), true))
                            .on_click(cx.listener(move |this, _, _, cx| this.set_editor_kind(kind, cx)))
                    }))
                }),
        )
        .child(field(focused == Some(Field::Title)).font_weight(FontWeight::MEDIUM).child(Input::new(&editor.title)))
        .child(field(focused == Some(Field::Body)).child(Textarea::new(&editor.body)))
        .child(field(focused == Some(Field::Tags)).child(Input::new(&editor.tags)))
        .when(editor.id.is_none() && editor.kind == KnowledgeKind::Decision, |c| {
            c.child(small("Une décision t’engage : les agents la suivent, et seul toi pourras la changer."))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().flex_1().child(small("Entrée enregistre (Ctrl Entrée dans le texte) ; Échap annule.")))
                .child(
                    ui::button("kn-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), true)
                        .on_click(cx.listener(|this, _, w, cx| this.close_knowledge_form(w, cx))),
                )
                .child(
                    ui::button("kn-save", "Enregistrer", ButtonKind::Primary, None, true)
                        .on_click(cx.listener(|this, _, w, cx| this.save_knowledge(w, cx))),
                ),
        )
}
