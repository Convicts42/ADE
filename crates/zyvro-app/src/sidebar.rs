//! La barre latérale : les intentions, chacune avec son fil, rangées par ce
//! qu'elles attendent ; puis « Maintenant », la Mémoire, les Coûts et les Réglages.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, div};
use zyvro_core::ids::IntentId;
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::{Action, Destination, IconName, ProjectState};
use zyvro_engine::AgentKind;

use crate::theme::{self, Tone, radius, size, sp, text, u};
use crate::ui::{self, Lead};
use crate::workspace::{Edge, View, Workspace, edge_handle};

/// Intentions terminées montrées d'emblée ; les autres se déplient.
pub(crate) const DONE_SHOWN: usize = 12;

/// Une intention dans la barre latérale.
pub(crate) struct Row {
    pub(crate) id: IntentId,
    pub(crate) title: String,
    /// Le texte complet de l'intention, pour l'infobulle.
    pub(crate) full: String,
    pub(crate) note: String,
    pub(crate) tone: Option<Tone>,
    pub(crate) waiting: usize,
}

/// Une tâche prête qu'aucune session n'a prise et que rien de propre à elle ne retient.
pub(crate) fn idle_ready(s: &ProjectState, t: &zyvro_core::work::Task) -> bool {
    t.stage == Stage::Ready && t.agent.is_none() && s.effective_flag(t).is_none() && (s.in_flight(t) || s.overlap_blocker(t).is_none())
}

/// Les intentions, en trois groupes : celles qui t'attendent, celles qui
/// avancent, celles qui sont terminées (toutes : l'affichage en replie une
/// partie). Les plus récentes d'abord.
pub(crate) fn sidebar_rows(s: &ProjectState, manager_on: Option<&str>, held: Option<&str>) -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let (mut waiting, mut active, mut done) = (Vec::new(), Vec::new(), Vec::new());
    for intent in s.intents.values().rev() {
        if intent.status == IntentStatus::Dropped {
            continue;
        }
        let open: Vec<_> = s.open_decisions().filter(|d| s.intent_of(d) == Some(intent.id)).collect();
        let row = |note: String, tone: Option<Tone>| Row { id: intent.id, title: intent.title(), full: intent.text.trim().chars().take(400).collect(), note: ui::capitalize(&note), tone, waiting: open.len() };
        if let Some(first) = open.first() {
            waiting.push(row(first.kind.label().to_owned(), Some(Tone::Attention)));
            continue;
        }
        if intent.status == IntentStatus::Done {
            done.push(row("terminée".to_owned(), Some(Tone::Success)));
            continue;
        }
        let tasks: Vec<_> = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
        let archived = intent.tasks.len() - tasks.len();
        let merged = archived + tasks.iter().filter(|t| t.stage == Stage::Merged).count();
        let working = tasks.iter().filter(|t| matches!(t.stage, Stage::Running | Stage::Verifying | Stage::Review | Stage::Approved)).count();
        let stuck = held.filter(|_| tasks.iter().any(|t| idle_ready(s, t)));
        let total = intent.tasks.len();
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
                _ if working > 0 => (format!("{merged}/{total} {} · {working} en cours", ui::plural_word(merged, "fusionnée")), Some(Tone::Running)),
                _ => (format!("{merged}/{total} {}", ui::plural_word(merged, "fusionnée")), None),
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
        let root = self.engine.root().display().to_string();
        let waiting_commits = match self.agents.main_follow() {
            Some(zyvro_engine::git::Follow::Dirty(n) | zyvro_engine::git::Follow::Diverged(n)) => n,
            _ => 0,
        };
        let branch = self.snapshot.branch.clone().map(|b| if waiting_commits > 0 { format!("{b} · {waiting_commits} en attente") } else { b });
        let view = self.view;
        let new_on = view == View::NewIntent;
        let width = self.sidebar_w;
        // Au-delà, le titre est coupé : l'infobulle le donne en entier (estimation
        // à 6,5 px par caractère, une fois ôtés marges, repère et pastille).
        let fits = ((width - 80.) / 6.5).max(8.) as usize;

        let done_total = done.len();
        let hidden = done_total.saturating_sub(DONE_SHOWN);
        let show_all = self.show_all_done;
        let done: Vec<Row> = if show_all { done } else { done.into_iter().take(DONE_SHOWN).collect() };

        let groups = [("T’attend", waiting), ("En cours", active), ("Terminées", done)];
        let mut sections: Vec<AnyElement> = Vec::new();
        for (title, rows) in groups {
            if rows.is_empty() {
                continue;
            }
            let count = if title == "Terminées" { done_total } else { rows.len() };
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .child(group_header(title, count))
                    .children(rows.into_iter().map(|row| intent_row(row, view, fits, cx)))
                    .when(title == "Terminées" && hidden > 0, |d| d.child(more_row(show_all, hidden, cx)))
                    .into_any_element(),
            );
        }
        let empty = sections.is_empty();

        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .w(u(width))
            .bg(theme::bg_panel())
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .id("sidebar-project")
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .px(u(sp::S7))
                    .pt(u(sp::S6))
                    .pb(u(sp::S4))
                    .tooltip(ui::tooltip(root))
                    .child(ui::icon(IconName::Cube, 16., theme::text_secondary()))
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                    // La branche cède toujours la place au nom du projet.
                    .when_some(branch, |row, branch| {
                        row.child(
                            div()
                                .id("sidebar-branch")
                                .flex()
                                .flex_none()
                                .max_w(u(width * 0.42))
                                .min_w_0()
                                .tooltip(ui::tooltip(format!("Branche : {branch}")))
                                .child(ui::tag(branch)),
                        )
                    }),
            )
            .child(
                div().px(u(sp::S4)).child(
                    div()
                        .id("new-intent")
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .px(u(sp::S4))
                        .h(u(size::ROW))
                        .rounded(u(radius::MD))
                        .border_1()
                        .border_color(if new_on { theme::focus_ring() } else { theme::border_default() })
                        .when(new_on, |d| d.bg(theme::bg_selected()))
                        .text_color(theme::text_primary())
                        .cursor_pointer()
                        .when(!new_on, |d| d.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong())))
                        .active(|s| s.bg(theme::bg_active()))
                        .tooltip(ui::tooltip_keys("Dire au manager ce que tu veux obtenir", &["Ctrl", "N"]))
                        .on_click(cx.listener(|this, _, w, cx| this.run(Action::NewIntent, w, cx)))
                        .child(ui::icon(IconName::Plus, 14., theme::text_primary()))
                        .child(div().flex_1().text_size(u(text::CONTROL)).child("Nouvelle intention"))
                        .child(ui::kbd_group(&["Ctrl", "N"])),
                ),
            )
            .child(div().px(u(sp::S4)).pt(u(sp::S3)).child(now_row(view == View::Screen(Destination::Atelier), busy, atelier as u32, cx)))
            .child(ui::scroll_y(
                "sidebar-scrollbar",
                &self.sidebar_scroll,
                div()
                    .id("sidebar-intents")
                    .flex()
                    .flex_col()
                    .px(u(sp::S4))
                    .pb(u(sp::S4))
                    .children(sections)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(u(sp::S4))
                                .pt(u(sp::S7))
                                .text_size(u(text::SM))
                                .text_color(theme::text_tertiary())
                                .child("Pas encore d’intention : dis au manager ce que tu veux obtenir."),
                        )
                    }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .px(u(sp::S4))
                    .py(u(sp::S4))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .children(Destination::ALL.into_iter().filter(|d| *d != Destination::Atelier).map(|dest| nav_row(dest, view == View::Screen(dest), cx))),
            )
            .child(edge_handle("sidebar-resize", Edge::Sidebar, self.resizing).right_0())
    }
}

/// En-tête d'un groupe d'intentions : petites capitales et compteur.
fn group_header(title: &str, count: usize) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .px(u(sp::S4))
        .pt(u(sp::S6))
        .pb(u(sp::S2))
        .child(ui::label(title))
        .child(div().text_size(u(text::XS)).text_color(theme::text_disabled()).font_features(theme::tabular()).child(count.to_string()))
}

fn intent_row(row: Row, view: View, fits: usize, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let on = view == View::Intent(row.id);
    let id = row.id;
    let long = row.title.chars().count() > fits;
    let tooltip = (long || row.full.trim() != row.title).then(|| row.full.clone());
    ui::list_row_detail(SharedString::from(format!("intent-{id}")), Lead::Dot(row.tone), row.title, row.note, on)
        .when_some(tooltip, |d, t| d.tooltip(ui::tooltip(t)))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
        .when(row.waiting > 0, |d| d.child(ui::badge(row.waiting as u32)))
}

/// « Voir les N autres » sous les intentions terminées, ou « Réduire ».
fn more_row(open: bool, hidden: usize, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let label = if open { "Réduire".to_owned() } else if hidden == 1 { "Voir l’autre".to_owned() } else { format!("Voir les {hidden} autres") };
    ui::list_row("done-more", Lead::Icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }), label, false)
        .h(u(size::ROW_COMPACT))
        .text_size(u(text::SM))
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_all_done = !this.show_all_done;
            cx.notify();
        }))
}

/// « Maintenant », en tête : combien d'agents travaillent, et ce qui t'attend hors des intentions.
fn now_row(on: bool, busy: usize, waiting: u32, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let dest = Destination::Atelier;
    let lead = if busy > 0 { Lead::Running } else { Lead::Icon(dest.icon()) };
    ui::list_row("now", lead, dest.label(), on)
        .tooltip(ui::tooltip_keys(dest.title(), dest.keys()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
        .when(busy > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(u(text::XS))
                    .font_features(theme::tabular())
                    .text_color(Tone::Running.text())
                    .child(ui::plural(busy, "agent")),
            )
        })
        .when(waiting > 0, |d| d.child(ui::badge(waiting)))
}

fn nav_row(dest: Destination, on: bool, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    ui::list_row(dest.slug(), Lead::Icon(dest.icon()), dest.label(), on)
        .tooltip(ui::tooltip_keys(dest.title(), dest.keys()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
}
