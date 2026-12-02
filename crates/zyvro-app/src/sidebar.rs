//! La barre latérale : les intentions, chacune avec son fil, rangées par ce
//! qu'elles attendent ; puis l'Atelier, le Projet, les Coûts et les Réglages.

use gpui_kit::prelude::*;
use gpui_kit::{Context, FontWeight, SharedString, div};
use zyvro_core::ids::IntentId;
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::{Action, Destination, IconName, ProjectState};
use zyvro_engine::AgentKind;

use crate::theme::{self, Tone, u};
use crate::ui;
use crate::workspace::{View, Workspace};

/// Intentions terminées montrées au plus ; les autres restent dans le journal.
const DONE_SHOWN: usize = 12;

/// Une intention dans la barre latérale.
pub(crate) struct Row {
    pub(crate) id: IntentId,
    pub(crate) title: String,
    pub(crate) note: String,
    pub(crate) tone: Option<Tone>,
    pub(crate) waiting: usize,
}

/// Une tâche prête qu'aucune session n'a prise et que rien de propre à elle ne retient.
pub(crate) fn idle_ready(s: &ProjectState, t: &zyvro_core::work::Task) -> bool {
    t.stage == Stage::Ready && t.agent.is_none() && s.effective_flag(t).is_none() && (s.in_flight(t) || s.overlap_blocker(t).is_none())
}

/// Les intentions, en trois groupes : celles qui t'attendent, celles qui
/// avancent, celles qui sont terminées. Les plus récentes d'abord.
pub(crate) fn sidebar_rows(s: &ProjectState, manager_on: Option<&str>, held: Option<&str>) -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let (mut waiting, mut active, mut done) = (Vec::new(), Vec::new(), Vec::new());
    for intent in s.intents.values().rev() {
        if intent.status == IntentStatus::Dropped {
            continue;
        }
        let open: Vec<_> = s.open_decisions().filter(|d| s.intent_of(d) == Some(intent.id)).collect();
        let row = |note: String, tone: Option<Tone>| Row { id: intent.id, title: intent.title(), note, tone, waiting: open.len() };
        if let Some(first) = open.first() {
            waiting.push(row(first.kind.label().to_owned(), Some(Tone::Attention)));
            continue;
        }
        if intent.status == IntentStatus::Done {
            if done.len() < DONE_SHOWN {
                done.push(row("terminée".to_owned(), Some(Tone::Success)));
            }
            continue;
        }
        let tasks: Vec<_> = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
        let archived = intent.tasks.len() - tasks.len();
        let merged = archived + tasks.iter().filter(|t| t.stage == Stage::Merged).count();
        let working = tasks.iter().filter(|t| matches!(t.stage, Stage::Running | Stage::Verifying | Stage::Review | Stage::Approved)).count();
        let stuck = held.filter(|_| tasks.iter().any(|t| idle_ready(s, t)));
        let (note, tone) = if let Some(why) = stuck {
            (format!("en pause : {why}"), Some(Tone::Attention))
        } else if manager_on == Some(intent.id.to_string().as_str()) {
            ("le manager répond".to_owned(), Some(Tone::Running))
        } else if intent.awaits_manager() {
            ("attend le manager".to_owned(), None)
        } else {
            match intent.status {
                IntentStatus::Open => ("en discussion".to_owned(), None),
                IntentStatus::Proposed => ("plan proposé".to_owned(), None),
                IntentStatus::Delivered => ("livrée".to_owned(), Some(Tone::Success)),
                _ if working > 0 => (format!("{merged}/{} fusionnées · {working} en cours", intent.tasks.len()), Some(Tone::Running)),
                _ => (format!("{merged}/{} fusionnées", intent.tasks.len()), None),
            }
        };
        active.push(row(note, tone));
    }
    (waiting, active, done)
}

impl Workspace {
    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let running = self.agents.agents();
        let manager_on = running.iter().find(|a| a.kind == AgentKind::Manager).map(|a| a.target.clone());
        let busy = running.len();
        let held = self.agents.start_blocker().map(|b| b.short);
        let (waiting, active, done, atelier) = self.engine.read(|s| {
            let (w, a, d) = sidebar_rows(s, manager_on.as_deref(), held.as_deref());
            let atelier = s.open_decisions().filter(|d| s.intent_of(d).is_none()).count();
            (w, a, d, atelier)
        });
        let name = self.engine.name();
        let waiting_commits = match self.agents.main_follow() {
            Some(zyvro_engine::git::Follow::Dirty(n) | zyvro_engine::git::Follow::Diverged(n)) => n,
            _ => 0,
        };
        let branch = self.snapshot.branch.clone().map(|b| if waiting_commits > 0 { format!("{b} · {waiting_commits} en attente") } else { b });
        let view = self.view;
        let new_on = view == View::NewIntent;

        let groups = [("T’attend", waiting), ("En cours", active), ("Terminées", done)];
        let mut sections = Vec::new();
        for (title, rows) in groups {
            if rows.is_empty() {
                continue;
            }
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(2.))
                    .child(div().px(u(8.)).pt(u(12.)).pb(u(4.)).text_size(u(11.)).text_color(theme::text_tertiary()).child(title))
                    .children(rows.into_iter().map(|row| intent_row(row, view, cx))),
            );
        }
        let empty = sections.is_empty();

        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(u(264.))
            .bg(theme::bg_panel())
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .px(u(14.))
                    .pt(u(12.))
                    .pb(u(8.))
                    .child(ui::icon(IconName::Cube, 16., theme::text_secondary()))
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                    .when_some(branch, |row, branch| row.child(ui::tag(branch))),
            )
            .child(
                div().px(u(8.)).child(
                    div()
                        .id("new-intent")
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .px(u(8.))
                        .h(u(32.))
                        .rounded(u(6.))
                        .border_1()
                        .border_color(if new_on { theme::focus_ring() } else { theme::border_default() })
                        .when(new_on, |d| d.bg(theme::bg_selected()))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, w, cx| this.run(Action::NewIntent, w, cx)))
                        .child(ui::icon(IconName::Plus, 14., theme::text_primary()))
                        .child(div().flex_1().text_size(u(12.5)).child("Nouvelle intention"))
                        .child(ui::kbd_group(&["Ctrl", "N"])),
                ),
            )
            .child(div().px(u(8.)).pt(u(6.)).child(now_row(view == View::Screen(Destination::Atelier), busy, atelier as u32, cx)))
            .child(
                div()
                    .id("sidebar-intents")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(u(8.))
                    .pb(u(8.))
                    .children(sections)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(u(8.))
                                .pt(u(16.))
                                .text_size(u(12.))
                                .text_color(theme::text_tertiary())
                                .child("Pas encore d’intention. Dis ce que tu veux obtenir : le manager te répond dans son fil."),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(2.))
                    .px(u(8.))
                    .py(u(8.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .children(Destination::ALL.into_iter().filter(|d| *d != Destination::Atelier).map(|dest| nav_row(dest, view == View::Screen(dest), 0, cx))),
            )
    }
}

fn intent_row(row: Row, view: View, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let on = view == View::Intent(row.id);
    let id = row.id;
    div()
        .id(SharedString::from(format!("intent-{id}")))
        .flex()
        .items_start()
        .gap(u(8.))
        .px(u(8.))
        .py(u(6.))
        .rounded(u(6.))
        .cursor_pointer()
        .when(on, |d| d.bg(theme::bg_selected()))
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
        .child(div().pt(u(5.)).child(ui::dot(row.tone, true)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(u(12.5))
                        .text_color(if on { theme::text_primary() } else { theme::text_secondary() })
                        .child(row.title),
                )
                .child(div().truncate().text_size(u(11.)).text_color(theme::text_tertiary()).child(row.note)),
        )
        .when(row.waiting > 0, |d| d.child(div().pt(u(2.)).child(ui::badge(row.waiting as u32))))
}

/// « Maintenant », en tête : combien d'agents travaillent, et ce qui t'attend hors des intentions.
fn now_row(on: bool, busy: usize, waiting: u32, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let dest = Destination::Atelier;
    div()
        .id("now")
        .flex()
        .items_center()
        .gap(u(10.))
        .px(u(8.))
        .h(u(32.))
        .rounded(u(6.))
        .cursor_pointer()
        .when(on, |d| d.bg(theme::bg_selected()))
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
        .child(ui::dot(if busy > 0 { Some(Tone::Running) } else { None }, true))
        .child(div().flex_1().text_size(u(12.5)).child(dest.label()))
        .when(busy > 0, |d| {
            d.child(div().text_size(u(11.)).text_color(Tone::Running.text()).child(format!("{busy} agent{}", if busy > 1 { "s" } else { "" })))
        })
        .when(waiting > 0, |d| d.child(ui::badge(waiting)))
}

fn nav_row(dest: Destination, on: bool, badge: u32, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .id(dest.slug())
        .flex()
        .items_center()
        .gap(u(10.))
        .px(u(8.))
        .h(u(30.))
        .rounded(u(6.))
        .cursor_pointer()
        .group(ui::HOVER)
        .when(on, |d| d.bg(theme::bg_selected()))
        .hover(|s| s.bg(theme::bg_hover()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
        .child(ui::icon_hover(dest.icon(), 16., if on { theme::text_primary() } else { theme::text_tertiary() }, theme::text_primary()))
        .child(div().flex_1().text_size(u(12.5)).text_color(if on { theme::text_primary() } else { theme::text_secondary() }).child(dest.label()))
        .when(badge > 0, |d| d.child(ui::badge(badge)))
}
