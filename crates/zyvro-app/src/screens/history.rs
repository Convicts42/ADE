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
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Tâches montrées par intention ; le reste se résume en une ligne.
const TASKS_SHOWN: usize = 4;

fn small(text: impl Into<String>) -> Div {
    div().text_size(u(11.)).text_color(theme::text_tertiary()).child(text.into())
}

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
    let stat = |value: String, label: &str| {
        ui::card()
            .flex()
            .flex_col()
            .gap(u(4.))
            .flex_1()
            .min_w(u(150.))
            .px(u(16.))
            .py(u(12.))
            .child(div().text_size(u(20.)).font_weight(FontWeight::SEMIBOLD).child(value))
            .child(small(label.to_owned()))
    };
    let since = o.since.map_or_else(|| "—".to_owned(), |at| format_day(local_day(at, offset)));
    div()
        .flex()
        .flex_wrap()
        .gap(u(12.))
        .child(stat(o.delivered.to_string(), if o.delivered > 1 { "intentions livrées" } else { "intention livrée" }))
        .child(stat(o.merged_tasks.to_string(), if o.merged_tasks > 1 { "tâches fusionnées" } else { "tâche fusionnée" }))
        .child(stat(
            format_tokens(o.totals.tokens.billable()),
            &format!("jetons hors cache · {} éq. API", format_cents(o.totals.cost_cents)),
        ))
        .child(stat(since, "début de l’histoire"))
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
            return div()
                .flex()
                .flex_col()
                .gap(u(16.))
                .child(empty_state(
                    IconName::Clock,
                    None,
                    "Rien de livré pour l’instant",
                    "Chaque intention livrée prendra place ici, avec ses tâches, ce qu’elles ont fait et ce qu’elles ont coûté. Tu y retrouveras le fil du projet, même dans des mois.",
                ))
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
            .gap(u(14.))
            .child(overview_strip(&overview, offset))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .px(u(10.))
                    .py(u(6.))
                    .rounded(u(6.))
                    .bg(gpui_kit::rgb(0x0A0B0F))
                    .border_1()
                    .border_color(if focused { theme::focus_ring() } else { theme::border_default() })
                    .text_size(u(12.5))
                    .child(ui::icon(IconName::Search, 14., theme::text_tertiary()))
                    .child(div().flex_1().min_w_0().child(Input::new(&input))),
            )
            .when(empty, |d| {
                d.child(div().py(u(18.)).text_size(u(12.)).text_color(theme::text_tertiary()).child(format!(
                    "Rien ne correspond à « {} » dans les {total} intentions de l’histoire.",
                    query.trim()
                )))
            })
            .children(days.into_iter().map(|(day, list)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .pt(u(6.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(8.))
                            .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(day_heading(day, today)))
                            .child(small(if list.len() > 1 { format!("{} intentions", list.len()) } else { "1 intention".to_owned() })),
                    )
                    .children(list.iter().map(|e| self.history_card(e, now, cx).into_any_element()))
            }))
            .when(more > 0, |d| {
                d.child(
                    div().flex().items_center().gap(u(10.)).pt(u(4.)).child(small(format!("{more} de plus, plus anciennes"))).child(
                        ui::button("history-more", "Montrer plus", ButtonKind::Ghost, None, true)
                            .on_click(cx.listener(|this, _, _, cx| this.show_more_history(cx))),
                    ),
                )
            })
            .when(!searching && overview.forgotten > 0, |d| {
                d.child(small(format!(
                    "{} intentions plus anciennes ne sont plus que dans le journal (.zyvro/events.jsonl).",
                    overview.forgotten
                )))
            })
            .into_any_element()
    }

    /// Une intention de l'histoire : ce qu'elle voulait, ce que ses tâches ont fait.
    fn history_card(&self, e: &Entry, now: u64, cx: &Context<Self>) -> Div {
        let id = e.intent;
        let mut meta = vec![e.intent.to_string()];
        let merged = e.merged();
        meta.push(match (merged, e.tasks.len()) {
            (0, 0) => "aucune tâche".to_owned(),
            (m, n) if m == n => format!("{m} tâche{} fusionnée{}", plural(m), plural(m)),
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
        let title = div()
            .id(ElementId::Name(format!("history-{id}").into()))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(u(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(e.title.clone())
            .when(e.in_memory, |t| {
                t.cursor_pointer()
                    .hover(|h| h.text_color(theme::focus_ring()))
                    .on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
            });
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
                    .gap(u(10.))
                    .child(status_pill(e))
                    .child(title)
                    .child(small(ui::ago(e.finished_at, now)))
                    .when(e.in_memory, |d| d.child(ui::icon(IconName::ChevronRight, 14., theme::text_tertiary()))),
            )
            .child(small(meta.join(" · ")))
            .when(!e.tasks.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(5.))
                        .pl(u(2.))
                        .children(e.tasks.iter().take(TASKS_SHOWN).map(|t| {
                            div()
                                .flex()
                                .items_start()
                                .gap(u(8.))
                                .child(div().pt(u(5.)).child(ui::dot(Some(if t.merged { Tone::Success } else { Tone::Neutral }), true)))
                                .child(div().w(u(44.)).flex_none().child(mono(t.id.to_string())))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(u(12.))
                                        .line_height(relative(1.5))
                                        .child(div().text_color(theme::text_primary()).child(t.title.clone()))
                                        .when_some(t.summary.as_deref().map(first_sentence).filter(|s| !s.is_empty()), |d, s| {
                                            d.child(div().text_color(theme::text_secondary()).child(s))
                                        }),
                                )
                        }))
                        .when(hidden > 0, |d| d.child(small(format!("et {hidden} autre{}", plural(hidden))))),
                )
            })
            .when(!e.in_memory, |c| c.child(small("Archivée : son fil complet reste dans le journal du projet.")))
    }
}

fn plural(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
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
