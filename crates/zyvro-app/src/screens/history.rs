//! L'histoire du projet : ce qui a été livré, jour par jour, du plus récent au
//! plus ancien. Pour qui revient après des semaines : quoi, quand, par quelles
//! tâches, pour combien ; et le fil de chaque intention tant qu'il est là.

use gpui_kit::base::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, div, relative};
use zyvro_core::IconName;
use zyvro_core::cost::{format_cents, format_tokens};
use zyvro_core::history::{self, Entry, Overview};
use zyvro_core::text::{day_heading, format_day, format_duration, local_day};
use zyvro_core::work::IntentStatus;
use zyvro_engine::engine::{local_offset_minutes, now_ms};

use super::{empty_state, mono};
use crate::knowledge_view::Field;
use crate::theme::{self, Tone, leading, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Tâches montrées par intention ; le reste se résume en une ligne.
const TASKS_SHOWN: usize = 4;
/// Colonne des identifiants de tâche (« T-123 »), pour aligner les titres.
const ID_W: f32 = 48.;

/// Ce qu'elle est devenue, en un mot.
fn status_pill(e: &Entry) -> Div {
    let (label, tone) = match e.status {
        IntentStatus::Delivered => ("À valider", Some(Tone::Attention)),
        IntentStatus::Done => ("Livrée", Some(Tone::Success)),
        _ if e.reverted() => ("Annulée", Some(Tone::Drift)),
        _ => ("Abandonnée", None),
    };
    ui::pill(label, tone, true)
}

/// Caractères d'un résumé de tâche sur sa carte.
const SUMMARY_SHOWN: usize = 230;

/// L'essentiel du résumé : sa première phrase (un « ; » ne coupe pas, il
/// annonce souvent le bug corrigé), sans dépasser deux lignes environ.
fn first_sentence(text: &str) -> String {
    let end = text.char_indices().find(|(i, c)| matches!(c, '.' | '\n') && text[i + c.len_utf8()..].starts_with([' ', '\n'])).map(|(i, _)| i);
    let line = end.map_or(text, |i| &text[..i]).trim();
    if line.chars().count() > SUMMARY_SHOWN { line.chars().take(SUMMARY_SHOWN - 1).collect::<String>() + "…" } else { line.to_owned() }
}

/// Quatre chiffres pour tout le projet.
fn overview_strip(o: &Overview, offset: i32) -> Div {
    let since = o.since.map_or_else(|| "—".to_owned(), |at| format_day(local_day(at, offset)));
    div()
        .flex()
        .flex_wrap()
        .gap(u(sp::S6))
        .child(ui::stat_tile(if o.delivered > 1 { "Intentions livrées" } else { "Intention livrée" }, o.delivered.to_string(), None, None))
        .child(ui::stat_tile(if o.merged_tasks > 1 { "Tâches fusionnées" } else { "Tâche fusionnée" }, o.merged_tasks.to_string(), None, None))
        .child(ui::stat_tile(
            "Jetons hors cache",
            format_tokens(o.totals.tokens.billable()),
            Some(format!("{} éq. API", format_cents(o.totals.cost_cents)).into()),
            None,
        ))
        .child(ui::stat_tile("Début de l’histoire", since, None, None))
}

impl Workspace {
    pub(crate) fn render_history(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let offset = local_offset_minutes();
        let Some(view) = self.knowledge_view.as_ref() else { return div().into_any_element() };
        let query = view.history_query.read(cx).value().to_string();
        let (shown, focused, input) = (view.history_shown, view.focused == Some(Field::HistoryQuery), view.history_query.clone());
        let (found, total, overview) = self.engine.read(|s| {
            let all = history::entries(s);
            let o = history::overview(s, &all);
            let total = all.len();
            (all.into_iter().filter(|e| e.matches(&query)).collect::<Vec<Entry>>(), total, o)
        });
        let searching = !query.trim().is_empty();

        if total == 0 {
            return empty_state(
                IconName::Clock,
                None,
                "Rien de livré pour l’instant",
                "Chaque intention livrée prendra place ici, avec ses tâches, ce qu’elles ont fait et ce qu’elles ont coûté. Tu y retrouveras le fil du projet, même dans des mois.",
            )
            .into_any_element();
        }

        let today = local_day(now, offset);
        let more = found.len().saturating_sub(shown);
        let mut days: Vec<(i64, Vec<Entry>)> = Vec::new();
        for e in found.into_iter().take(shown) {
            let day = local_day(e.finished_at, offset);
            match days.last_mut() {
                Some((d, list)) if *d == day => list.push(e),
                _ => days.push((day, vec![e])),
            }
        }
        let empty = days.is_empty();

        div()
            .flex()
            .flex_col()
            .gap(u(sp::S7))
            .child(overview_strip(&overview, offset))
            .child(
                ui::input_frame(focused, false)
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .px(u(sp::S5))
                    .py(u(sp::S3))
                    .child(ui::icon(IconName::Search, 14., theme::text_tertiary()))
                    .child(div().flex_1().min_w_0().child(Input::new(&input))),
            )
            .when(empty, |d| {
                d.child(ui::empty_inline(
                    IconName::Search,
                    format!("Rien ne correspond à « {} » parmi les {total} intentions de l’histoire.", query.trim()),
                ))
            })
            .children(days.into_iter().map(|(day, list)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S4))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(sp::S4))
                            .pt(u(sp::S3))
                            .child(div().text_size(u(text::BASE)).font_weight(FontWeight::SEMIBOLD).child(day_heading(day, today)))
                            .child(ui::meta(ui::plural(list.len(), "intention"))),
                    )
                    .children(list.iter().map(|e| self.history_card(e, now, cx).into_any_element()))
            }))
            .when(more > 0, |d| {
                d.child(
                    div().flex().items_center().gap(u(sp::S5)).pt(u(sp::S2)).child(ui::meta(format!("{more} de plus, plus anciennes"))).child(
                        ui::button("history-more", "Montrer plus", ButtonKind::Ghost, None, true)
                            .on_click(cx.listener(|this, _, _, cx| this.show_more_history(cx))),
                    ),
                )
            })
            .when(!searching && overview.forgotten > 0, |d| {
                let n = overview.forgotten as usize;
                d.child(ui::meta(format!(
                    "{} plus {} ne {} plus que dans le journal du projet.",
                    ui::plural(n, "intention"),
                    ui::plural_word(n, "ancienne"),
                    if n > 1 { "sont" } else { "est" }
                )))
            })
            .into_any_element()
    }

    /// Une intention de l'histoire, cliquable en entière : ce qu'elle voulait,
    /// ce que ses tâches ont fait. Archivée, son fil se relit depuis le journal.
    fn history_card(&self, e: &Entry, now: u64, cx: &Context<Self>) -> impl IntoElement {
        let id = e.intent;
        let mut meta = vec![e.intent.to_string()];
        let merged = e.merged();
        meta.push(match (merged, e.tasks.len()) {
            (0, 0) => "aucune tâche".to_owned(),
            (m, n) if m == n => format!("{} {}", ui::plural(m, "tâche"), ui::plural_word(m, "fusionnée")),
            (m, n) => format!("{m} sur {n} tâches fusionnées"),
        });
        if e.finished_at > e.created_at {
            meta.push(format!("en {}", format_duration(e.finished_at - e.created_at)));
        }
        if e.totals.runs > 0 {
            meta.push(format!("{} jetons", format_tokens(e.totals.tokens.billable())));
            if e.totals.cost_cents > 0 {
                meta.push(format!("{} éq. API", format_cents(e.totals.cost_cents)));
            }
        }
        let hidden = e.tasks.len().saturating_sub(TASKS_SHOWN);
        ui::card_interactive(ElementId::Name(format!("history-{id}").into()), false)
            .flex()
            .flex_col()
            .gap(u(sp::S4))
            .px(u(sp::S7))
            .py(u(sp::S6))
            .on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S5))
                    .child(status_pill(e))
                    .child(div().flex_1().min_w_0().truncate().text_size(u(text::BASE)).font_weight(FontWeight::SEMIBOLD).child(e.title.clone()))
                    .child(ui::meta(ui::ago(e.finished_at, now)).flex_none()),
            )
            .child(ui::meta(meta.join(" · ")).font_features(theme::tabular()))
            .when(!e.tasks.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S3))
                        .children(e.tasks.iter().take(TASKS_SHOWN).map(|t| {
                            div()
                                .flex()
                                .items_start()
                                .gap(u(sp::S4))
                                .child(div().pt(u(sp::S2)).child(ui::dot(Some(if t.merged { Tone::Success } else { Tone::Neutral }), true)))
                                .child(div().flex_none().min_w(u(ID_W)).child(mono(t.id.to_string())))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(u(text::SM))
                                        .line_height(relative(leading::NORMAL))
                                        .child(div().text_color(theme::text_primary()).child(t.title.clone()))
                                        .when_some(t.summary.as_deref().map(first_sentence).filter(|s| !s.is_empty()), |d, s| {
                                            d.child(div().text_color(theme::text_secondary()).child(s))
                                        }),
                                )
                        }))
                        .when(hidden > 0, |d| d.child(ui::meta(format!("et {} {}", hidden, ui::plural_word(hidden, "autre"))))),
                )
            })
            .when(!e.in_memory, |c| c.child(ui::meta("Archivée : son fil se relit depuis le journal du projet, en lecture seule.")))
    }
}

#[cfg(test)]
mod tests {
    use super::first_sentence;

    #[test]
    fn a_summary_shows_its_first_sentence() {
        assert_eq!(first_sentence("9 tests ajoutés. Bug corrigé : Image."), "9 tests ajoutés");
        assert_eq!(first_sentence("9 tests ; bug corrigé : Image. Ensuite"), "9 tests ; bug corrigé : Image", "le « ; » annonce souvent l’essentiel");
        assert_eq!(first_sentence("v1.2 publiée"), "v1.2 publiée", "un point dans un mot ne coupe pas");
        assert_eq!(first_sentence("Une seule phrase"), "Une seule phrase");
    }
}
