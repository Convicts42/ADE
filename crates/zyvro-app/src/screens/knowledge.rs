//! Savoir : tes décisions et ce que les agents ont appris, conservés pour
//! ceux qui viennent après. Les plus récents d'abord.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, relative};
use zyvro_core::IconName;
use zyvro_core::knowledge::{Knowledge, KnowledgeKind, ProjectMap};
use zyvro_engine::engine::now_ms;

use super::{empty_state, mono, section_title};
use crate::theme::FONT_MONO;
use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::Workspace;

/// Au-delà, l'écran montre les plus récentes ; les agents cherchent dans tout.
const SHOWN: usize = 100;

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
                .when_some(map, |d, m| {
                    d.child(
                        div()
                            .text_size(u(11.))
                            .text_color(theme::text_tertiary())
                            .child(format!("version {} · {} · {}", m.version, m.by.label(), ui::ago(m.at, now))),
                    )
                }),
        )
        .child(match map {
            Some(m) => div()
                .font_family(FONT_MONO)
                .text_size(u(11.5))
                .line_height(relative(1.5))
                .text_color(theme::text_secondary())
                .child(m.text.clone())
                .when_some(m.note.clone(), |d, note| {
                    d.child(div().pt(u(6.)).font_family(theme::FONT_SANS).text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("Dernier changement : {note}")))
                }),
            None => div()
                .text_size(u(12.))
                .text_color(theme::text_secondary())
                .child("Pas encore écrite : le manager l’écrira après sa première exploration du dépôt."),
        })
}

impl Workspace {
    pub(crate) fn render_knowledge(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        let (entries, total, map) = self.engine.read(|s| {
            (s.knowledge.iter().rev().take(SHOWN).cloned().collect::<Vec<Knowledge>>(), s.knowledge.len(), s.project_map.clone())
        });
        if entries.is_empty() && map.is_none() {
            return empty_state(
                IconName::Book,
                None,
                "Le savoir du projet est vide",
                "Tes réponses aux questions des agents et ce qu’ils apprennent s’accumuleront ici. Les agents le consultent avant de redécouvrir quelque chose.",
            )
            .into_any_element();
        }
        let now = now_ms();
        div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(map_card(map.as_ref(), now))
            .when(!entries.is_empty(), |d| d.child(div().pt(u(10.)).child(section_title("Décisions, conventions, faits, leçons", Some(total)))))
            .children(entries.into_iter().map(|k| {
                let tone = match k.kind {
                    KnowledgeKind::Decision => Tone::Accent,
                    KnowledgeKind::Convention => Tone::Review,
                    KnowledgeKind::Fact => Tone::Neutral,
                    KnowledgeKind::Lesson => Tone::Drift,
                };
                ui::card()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .px(u(16.))
                    .py(u(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .child(ui::pill(k.kind.label(), Some(tone), true))
                            .child(div().flex_1().min_w_0().truncate().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(k.title.clone()))
                            .children(k.tags.iter().map(|t| ui::tag(t.clone())))
                            .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("{} · {}", k.by.label(), ui::ago(k.at, now))))
                            .child(mono(k.id.to_string())),
                    )
                    .child(div().text_size(u(12.)).line_height(relative(1.55)).text_color(theme::text_secondary()).child(k.body.clone()))
                    .when_some(k.source, |c, src| {
                        c.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("Issue de la décision {src}")))
                    })
            }))
            .when(total > SHOWN, |d| {
                d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child(format!("{} entrées plus anciennes, consultables par les agents.", total - SHOWN)))
            })
            .into_any_element()
    }
}
