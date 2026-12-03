//! La barre latérale : le projet, « Nouvelle intention », « Maintenant », puis
//! les intentions rangées par ce qu'elles attendent (t'attend, en cours,
//! terminées) ; la Mémoire, les Coûts et les Réglages en bas. Pas de bordure :
//! le ton de la surface la sépare du fil.

use std::collections::HashMap;

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, Entity, FontWeight, MouseButton, SharedString, Stateful, Subscription, Window, div, relative};
use serde_json::json;
use zyvro_core::decision::DecisionKind;
use zyvro_core::ids::IntentId;
use zyvro_core::work::{Flag, IntentStatus, Stage};
use zyvro_core::{Action, Actor, Destination, IconName, ProjectState, tools};
use zyvro_engine::AgentKind;

use crate::actions as act;
use crate::theme::{self, Tone, leading, radius, sp, text, u};
use crate::ui;
use crate::workspace::{Edge, MenuTarget, View, Workspace, edge_handle};

/// Intentions terminées montrées d'emblée ; les autres se déplient.
pub(crate) const DONE_SHOWN: usize = 12;

/// Le retrait de la barre (px) : le liseré de sélection se pose sur son bord.
const PAD_X: f32 = 14.0;
/// Le nom du projet (`t-heading`).
const PROJECT_NAME: f32 = 20.0;
/// Hauteur du bouton « Nouvelle intention » (maquette : 38 px).
const NEW_BUTTON_H: f32 = 34.0;
/// Les lignes de la barre : coins un peu plus doux que `radius::MD`.
const ROW_RADIUS: f32 = 9.0;

/// Une intention dans la barre latérale.
pub(crate) struct Row {
    pub(crate) id: IntentId,
    pub(crate) title: String,
    /// Le texte complet de l'intention, pour l'infobulle.
    pub(crate) full: String,
    pub(crate) note: String,
    pub(crate) tone: Option<Tone>,
    pub(crate) waiting: usize,
    /// Le genre de la première décision ouverte (la sous-ligne prend son icône).
    pub(crate) kind: Option<DecisionKind>,
    /// Tâches au travail (code, vérifications, relecture).
    pub(crate) working: usize,
    /// Sa dernière activité (message, tâche) : les plus vivantes en haut.
    pub(crate) activity: u64,
    /// Réponses du manager dans son fil.
    pub(crate) replies: usize,
    /// Une réponse du manager que tu n'as pas encore vue.
    pub(crate) unread: bool,
    /// Un brouillon t'y attend.
    pub(crate) draft: bool,
}

impl Row {
    /// Le filtre de la barre latérale garde cette ligne (mots sans accents, ou « I-12 »).
    fn matches(&self, folded: &str) -> bool {
        let hay = zyvro_core::text::fold(&format!("{} {} {}", self.id, self.title, self.full));
        folded.split_whitespace().all(|w| hay.contains(w))
    }
}

/// Le filtre des intentions de la barre latérale (Ctrl Maj F).
pub(crate) struct SidebarFilter {
    pub(crate) input: Entity<InputState>,
    pub(crate) focused: bool,
    _subscription: Subscription,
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
        let activity = intent
            .messages
            .last()
            .map_or(intent.created_at, |m| m.at)
            .max(intent.tasks.iter().filter_map(|t| s.tasks.get(t)).map(|t| t.updated_at).max().unwrap_or(0))
            .max(open.iter().map(|d| d.created_at).max().unwrap_or(0));
        let replies = intent.messages.iter().filter(|m| m.from == Actor::Manager).count();
        let row = |note: String, tone: Option<Tone>, working: usize| Row {
            activity,
            replies,
            unread: false,
            draft: false,
            id: intent.id,
            title: intent.title(),
            full: intent.text.trim().chars().take(400).collect(),
            note: ui::capitalize(&note),
            tone,
            waiting: open.len(),
            kind: open.first().map(|d| d.kind),
            working,
        };
        if let Some(first) = open.first() {
            waiting.push(row(first.kind.label().to_owned(), Some(Tone::Attention), 0));
            continue;
        }
        if intent.status == IntentStatus::Done {
            done.push(row("terminée".to_owned(), Some(Tone::Success), 0));
            continue;
        }
        let tasks: Vec<_> = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
        let archived = intent.tasks.len() - tasks.len();
        let merged = archived + tasks.iter().filter(|t| t.done() && !t.withdrawn()).count();
        let working = tasks.iter().filter(|t| matches!(t.stage, Stage::Running | Stage::Verifying | Stage::Review | Stage::Approved)).count();
        let stuck = held.filter(|_| tasks.iter().any(|t| idle_ready(s, t)));
        let total = intent.tasks.len() - tasks.iter().filter(|t| t.withdrawn()).count();
        // Arrêtées ou en échec, sans décision ouverte : elles attendent « Relancer » ou « Clore ».
        let halted = tasks.iter().filter(|t| !t.done() && t.agent.is_none() && matches!(t.flag, Some(Flag::Failed | Flag::Interrupted))).count();
        let (note, tone) = if let Some(why) = stuck {
            (format!("en pause : {why}"), Some(Tone::Attention))
        } else if halted > 0 && working == 0 {
            (format!("{} {} : à relancer ou clore", ui::plural(halted, "tâche"), ui::plural_word(halted, "arrêtée")), Some(Tone::Attention))
        } else if manager_on == Some(intent.id.to_string().as_str()) {
            ("le manager répond".to_owned(), Some(Tone::Running))
        } else if intent.awaits_manager() {
            ("attend le manager".to_owned(), None)
        } else {
            match intent.status {
                IntentStatus::Open => ("en discussion".to_owned(), None),
                IntentStatus::Proposed => ("plan proposé".to_owned(), None),
                IntentStatus::Delivered => ("livrée".to_owned(), Some(Tone::Success)),
                _ if working > 0 => (format!("{merged}/{total} {}", ui::plural_word(merged, "fusionnée")), Some(Tone::Running)),
                _ => (format!("{merged}/{total} {}", ui::plural_word(merged, "fusionnée")), None),
            }
        };
        active.push(row(note, tone, working));
    }
    // Ce qui bouge en dernier passe devant (les terminées restent dans leur ordre).
    waiting.sort_by_key(|r| std::cmp::Reverse(r.activity));
    active.sort_by_key(|r| std::cmp::Reverse(r.activity));
    (waiting, active, done)
}

/// Le renommage d'une intention, dans sa ligne de la barre latérale.
pub(crate) struct SidebarRename {
    pub(crate) intent: IntentId,
    pub(crate) input: Entity<InputState>,
    _subscription: Subscription,
}

impl Workspace {
    /// Ctrl Maj F : le filtre des intentions s'ouvre (ou reprend le clavier).
    pub(crate) fn open_sidebar_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_filter.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filtrer : un mot, I-12…"));
            let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
                if let Some(f) = this.sidebar_filter.as_mut() {
                    match event {
                        InputEvent::Focus => f.focused = true,
                        InputEvent::Blur => f.focused = false,
                        _ => {}
                    }
                }
                cx.notify();
            });
            self.sidebar_filter = Some(SidebarFilter { input, focused: true, _subscription: subscription });
        }
        if let Some(f) = &self.sidebar_filter {
            f.input.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    /// Échap dans le filtre : il se vide et se referme.
    pub(crate) fn close_sidebar_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_filter = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// F2, ou « Renommer » du menu contextuel : le titre devient un champ, dans sa ligne.
    pub(crate) fn rename_in_sidebar(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.engine.read(|s| s.intents.get(&id).filter(|i| i.may_rename(&Actor::Human)).map(|i| i.title())) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_sidebar_rename(true, window, cx),
            // Cliquer ailleurs garde le nouveau titre, comme Entrée.
            InputEvent::Blur => this.commit_sidebar_rename(false, window, cx),
            _ => {}
        });
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        self.sidebar_rename = Some(SidebarRename { intent: id, input, _subscription: subscription });
        cx.notify();
    }

    /// Enregistre le nouveau titre ; `refocus` : rend le clavier à la fenêtre.
    fn commit_sidebar_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.sidebar_rename.take() else { return };
        let title = rename.input.read(cx).value().trim().to_owned();
        let current = self.engine.read(|s| s.intents.get(&rename.intent).map(|i| i.title()));
        if !title.is_empty()
            && current.is_some_and(|c| c != title)
            && let Err(e) = self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": rename.intent, "title": title }))
        {
            self.notify_error("Renommage refusé", &e.to_string(), cx);
        }
        if refocus {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn cancel_sidebar_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Le champ perd le clavier : son « Blur » ne doit plus rien enregistrer.
        self.sidebar_rename = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let running = self.agents.agents();
        let manager_on = running.iter().find(|a| a.kind == AgentKind::Manager).map(|a| a.target.clone());
        let busy = running.len();
        let held = self.agents.start_blocker().map(|b| b.short);
        let (waiting, active, done, atelier, agents_by_intent) = self.engine.read(|s| {
            let (w, a, d) = sidebar_rows(s, manager_on.as_deref(), held.as_deref());
            let atelier = s.open_decisions().filter(|d| s.intent_of(d).is_none()).count();
            // Les agents au travail, rangés par intention (une tâche mène à la sienne).
            let mut by_intent: HashMap<IntentId, usize> = HashMap::new();
            for agent in &running {
                let intent = s
                    .tasks
                    .values()
                    .find(|t| t.id.to_string() == agent.target)
                    .map(|t| t.intent)
                    .or_else(|| s.intents.values().find(|i| i.id.to_string() == agent.target).map(|i| i.id));
                if let Some(i) = intent {
                    *by_intent.entry(i).or_default() += 1;
                }
            }
            (w, a, d, atelier, by_intent)
        });
        let name = self.engine.name();
        let root = self.engine.root().display().to_string();
        let waiting_commits = match self.agents.main_follow() {
            Some(zyvro_engine::git::Follow::Dirty(n) | zyvro_engine::git::Follow::Diverged(n)) => n,
            _ => 0,
        };
        let branch = self.snapshot.branch.clone();
        let view = self.view;
        let width = self.sidebar_w;
        // Au-delà, le titre est coupé : l'infobulle le donne en entier (estimation
        // à 7 px par caractère, une fois ôtés marges et repère).
        let fits = ((width - 2. * PAD_X - 40.) / 7.).max(8.) as usize;
        let renaming = self.sidebar_rename.as_ref().map(|r| (r.intent, r.input.clone()));
        let menu_on = match self.context_menu.as_ref().map(|m| m.target) {
            Some(MenuTarget::Intent(id)) => Some(id),
            _ => None,
        };

        // Non lu : une réponse du manager arrivée depuis ta dernière visite du fil.
        let drafts = self.composer.as_ref().map(|c| c.drafts.clone()).unwrap_or_default();
        let mark = |rows: Vec<Row>, seen: &mut HashMap<IntentId, usize>| -> Vec<Row> {
            rows.into_iter()
                .map(|mut r| {
                    let last = seen.entry(r.id).or_insert(r.replies);
                    if view == View::Intent(r.id) {
                        *last = r.replies;
                    }
                    r.unread = r.replies > *last;
                    r.draft = view != View::Intent(r.id) && drafts.get(&View::Intent(r.id)).is_some_and(|t| !t.trim().is_empty());
                    r
                })
                .collect()
        };
        let waiting = mark(waiting, &mut self.seen_replies);
        let active = mark(active, &mut self.seen_replies);
        // Le filtre : seules les intentions qui y répondent restent.
        let filter = self.sidebar_filter.as_ref().map(|f| (f.input.clone(), f.focused));
        let query = filter.as_ref().map(|(input, _)| zyvro_core::text::fold(input.read(cx).value().trim())).filter(|q| !q.is_empty());
        let keep = |rows: Vec<Row>| -> Vec<Row> {
            match &query {
                Some(q) => rows.into_iter().filter(|r| r.matches(q)).collect(),
                None => rows,
            }
        };
        let (waiting, active, done) = (keep(waiting), keep(active), keep(done));

        let done_total = done.len();
        let hidden = if query.is_some() { 0 } else { done_total.saturating_sub(DONE_SHOWN) };
        let show_all = self.show_all_done;
        let done: Vec<Row> = if show_all || query.is_some() { done } else { done.into_iter().take(DONE_SHOWN).collect() };

        let groups = [(Group::Waiting, waiting), (Group::Active, active), (Group::Done, done)];
        let mut sections: Vec<AnyElement> = Vec::new();
        for (group, rows) in groups {
            if rows.is_empty() {
                continue;
            }
            let count = if group == Group::Done { done_total } else { rows.len() };
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .child(group_header(group, count))
                    .children(rows.into_iter().map(|row| {
                        let agents = agents_by_intent.get(&row.id).copied().unwrap_or(0);
                        let editing = renaming.as_ref().filter(|(id, _)| *id == row.id).map(|(_, input)| input.clone());
                        let pressed = menu_on == Some(row.id);
                        intent_row(row, group, agents, editing, pressed, view, fits, cx)
                    }))
                    .when(group == Group::Done && hidden > 0, |d| d.child(more_row(show_all, hidden, cx)))
                    .into_any_element(),
            );
        }
        let empty = sections.is_empty();
        let filter_el = filter.map(|(input, focused)| {
            div()
                .px(u(PAD_X))
                .pt(u(sp::S4))
                .key_context("SidebarFilter")
                .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_sidebar_filter(w, cx)))
                .child(
                    ui::input_frame(focused, false)
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .px(u(sp::S4))
                        .child(ui::icon(IconName::Search, 13., theme::text_tertiary()))
                        .child(div().flex_1().min_w_0().text_size(u(text::SM)).child(Input::new(&input)))
                        .child(ui::icon_button("sidebar-filter-close", IconName::Close, "Fermer le filtre (Échap)").on_click(cx.listener(|this, _, w, cx| this.close_sidebar_filter(w, cx)))),
                )
        });
        let filtering = query.is_some();

        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .w(u(width))
            .h_full()
            .bg(theme::bg_panel())
            .border_r_1()
            .border_color(theme::border_subtle())
            // Le projet : son nom, sa branche en chasse fixe.
            .child(
                div()
                    .id("sidebar-project")
                    .flex()
                    .flex_col()
                    .gap(u(sp::S4))
                    .px(u(PAD_X + sp::S4))
                    .pt(u(22.))
                    .tooltip(ui::tooltip(root))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S3))
                            .child(ui::display(name, PROJECT_NAME).flex_1().min_w_0().truncate().line_height(relative(1.)))
                            .child(
                                ui::icon_button("sidebar-filter-open", IconName::Search, crate::platform::keys_in_text("Filtrer les intentions (Ctrl Maj F)"))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.open_sidebar_filter(w, cx);
                                    })),
                            ),
                    )
                    .when_some(branch, |d, branch| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(u(sp::S3))
                                .min_w_0()
                                .font_family(theme::font_mono())
                                .text_size(u(text::XS))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(1.))
                                .text_color(theme::text_tertiary())
                                .child(ui::icon(IconName::Branch, 14., theme::text_tertiary()))
                                .child(div().min_w_0().truncate().child(branch))
                                .when(waiting_commits > 0, |d| {
                                    d.child(div().flex_none().text_color(Tone::Attention.text()).child(format!("· {waiting_commits} en attente")))
                                }),
                        )
                    }),
            )
            // L'action principale : dire au manager ce que tu veux obtenir.
            .child(div().px(u(PAD_X)).pt(u(sp::S8)).pb(u(sp::S3)).child(new_intent_button(cx)))
            .child(div().px(u(PAD_X)).pt(u(sp::S2)).child(now_row(view == View::Screen(Destination::Atelier), busy, atelier as u32, cx)))
            .children(filter_el)
            .child(ui::scroll_y(
                "sidebar-scrollbar",
                &self.sidebar_scroll,
                div()
                    .id("sidebar-intents")
                    .flex()
                    .flex_col()
                    .px(u(PAD_X))
                    .pb(u(sp::S4))
                    .children(sections)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(u(sp::S5))
                                .pt(u(sp::S9))
                                .text_size(u(text::SM))
                                .line_height(relative(leading::NORMAL))
                                .text_color(theme::text_tertiary())
                                .child(if filtering { "Aucune intention ne correspond à ce filtre." } else { "Pas encore d’intention : dis au manager ce que tu veux obtenir." }),
                        )
                    }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .px(u(PAD_X))
                    .pt(u(sp::S5))
                    .pb(u(PAD_X))
                    .children(Destination::ALL.into_iter().filter(|d| *d != Destination::Atelier).map(|dest| nav_row(dest, view == View::Screen(dest), cx))),
            )
            .child(edge_handle("sidebar-resize", Edge::Sidebar, self.resizing).right_0())
    }
}

/// Les trois groupes d'intentions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Waiting,
    Active,
    Done,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::Waiting => "T’attend",
            Group::Active => "En cours",
            Group::Done => "Terminées",
        }
    }
}

/// Le bouton principal bleu, pleine largeur, avec son raccourci (`--control-lg`).
fn new_intent_button(cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .id("new-intent")
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .h(u(NEW_BUTTON_H))
        .pl(u(sp::S7 - 2.))
        .pr(u(sp::S4))
        .rounded(u(7.))
        .bg(theme::primary_fill())
        .text_color(theme::text_on_solid())
        .text_size(u(text::BASE))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::primary_fill_hover()))
        .active(|s| s.bg(theme::action_primary_active()))
        .tooltip(ui::tooltip_keys("Dire au manager ce que tu veux obtenir", &["Ctrl", "N"]))
        .on_click(cx.listener(|this, _, w, cx| this.run(Action::NewIntent, w, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(ui::icon(IconName::Plus, 16., theme::text_on_solid()))
                .child("Nouvelle intention"),
        )
        .child(ui::kbd_in_button("Ctrl N", true))
}

/// Le gabarit d'une ligne de la barre : survol, pressé, sélection (fond bleu
/// discret et trait bleu posé sur le bord de la barre, comme le rail du ZDS).
fn row_frame(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S5))
        .py(u(sp::S4))
        .rounded(u(ROW_RADIUS))
        .cursor_pointer()
        .group(ui::HOVER)
        .when(selected, |d| d.bg(theme::bg_selected()).child(edge_notch()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover())))
        .active(|s| s.bg(theme::bg_active()))
}

/// Le trait de la sélection, collé au bord gauche de la barre.
fn edge_notch() -> Div {
    div().absolute().left(u(-PAD_X)).top(u(sp::S5)).bottom(u(sp::S5)).w(u(2.)).rounded_r(u(2.)).bg(theme::focus_ring())
}

/// En-tête d'un groupe : capitales (ambre pour ce qui t'attend) et compteur à droite.
fn group_header(group: Group, count: usize) -> impl IntoElement {
    let eyebrow = ui::label(group.title()).when(group == Group::Waiting, |d| d.text_color(Tone::Attention.text()));
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(u(sp::S5))
        .pt(u(22.))
        .pb(u(sp::S3))
        .child(eyebrow)
        .child(
            div()
                .text_size(u(text::XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_disabled())
                .font_features(theme::tabular())
                .child(count.to_string()),
        )
}

/// Une intention : titre, puis une sous-ligne qui dit où elle en est.
#[allow(clippy::too_many_arguments)]
fn intent_row(
    row: Row,
    group: Group,
    agents: usize,
    editing: Option<Entity<InputState>>,
    pressed: bool,
    view: View,
    fits: usize,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let on = view == View::Intent(row.id);
    let id = row.id;
    let long = row.title.chars().count() > fits;
    let tooltip = (long || row.full.trim() != row.title).then(|| row.full.clone());
    let el_id = SharedString::from(format!("intent-{id}"));

    // Le repère : losange ambre (t'attend), anneau cyan (au travail), coche verte (terminée).
    let lead = match group {
        Group::Done => ui::icon(IconName::Check, 14., Tone::Success.solid()).into_any_element(),
        _ if row.tone == Some(Tone::Running) => div().flex().items_center().justify_center().size(u(sp::S7)).child(ui::running_dot(el_id.clone(), false)).into_any_element(),
        _ => div().flex().items_center().justify_center().size(u(sp::S7)).child(ui::dot(row.tone, false)).into_any_element(),
    };

    // La sous-ligne : l'icône de la décision attendue, ou l'avancement et les agents.
    let detail: Option<AnyElement> = match group {
        Group::Done => None,
        Group::Waiting => {
            let (icon, tone) = row.kind.map_or((IconName::Question, Tone::Attention), ui::decision_style);
            let more = row.waiting.saturating_sub(1);
            let text = if more > 0 { format!("{} · +{more}", row.note) } else { row.note.clone() };
            Some(detail_line().child(ui::icon(icon, 13., tone.text())).child(div().min_w_0().truncate().child(text)).into_any_element())
        }
        Group::Active => {
            let text = if agents > 0 {
                format!("{} · {}", row.note, ui::plural(agents, "agent"))
            } else if row.working > 0 {
                format!("{} · {} en cours", row.note, row.working)
            } else {
                row.note.clone()
            };
            Some(detail_line().child(div().min_w_0().truncate().child(text)).into_any_element())
        }
    };

    let title_color = if group == Group::Done && !on { theme::text_secondary() } else { theme::text_primary() };
    let (unread, draft) = (row.unread, row.draft);
    let body: AnyElement = match editing {
        // Le titre devient un champ, à la même place ; la sous-ligne reste.
        Some(input) => div()
            .flex()
            .flex_col()
            .gap(u(sp::S1))
            .flex_1()
            .min_w_0()
            .key_context("SidebarRename")
            .on_action(cx.listener(|this, _: &act::Close, w, cx| this.cancel_sidebar_rename(w, cx)))
            // Un clic dans le champ place le curseur ; il n'ouvre pas le fil.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                ui::input_frame(true, false)
                    .ml(u(-(sp::S3 + 1.)))
                    .px(u(sp::S3))
                    .rounded(u(radius::SM))
                    .text_size(u(text::CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .child(Input::new(&input)),
            )
            .children(detail)
            .into_any_element(),
        None => div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S3))
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(u(text::CONTROL))
                            .font_weight(if unread { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .line_height(relative(1.3))
                            .text_color(title_color)
                            .child(row.title.clone()),
                    )
                    .when(draft, |d| d.child(ui::icon(IconName::Edit, 12., theme::text_tertiary())))
                    .when(unread, |d| d.child(div().flex_none().size(u(7.)).rounded_full().bg(Tone::Accent.solid()))),
            )
            .children(detail)
            .into_any_element(),
    };

    row_frame(el_id, on)
        .when(pressed && !on, |d| d.bg(theme::bg_hover()))
        .when_some(tooltip, |d, t| d.tooltip(ui::tooltip(t)))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &gpui_kit::MouseDownEvent, w, cx| {
                cx.stop_propagation();
                this.open_context_menu(MenuTarget::Intent(id), e.position, w, cx);
            }),
        )
        .child(lead)
        .child(body)
}

/// La sous-ligne d'une intention : petite, discrète, une icône éventuelle devant.
fn detail_line() -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .min_w_0()
        .text_size(u(text::XS))
        .line_height(relative(1.3))
        .text_color(theme::text_tertiary())
        .font_features(theme::tabular())
}

/// « Voir les N autres » sous les intentions terminées, ou « Réduire ».
fn more_row(open: bool, hidden: usize, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let label = if open { "Réduire".to_owned() } else if hidden == 1 { "Voir l’autre".to_owned() } else { format!("Voir les {hidden} autres") };
    row_frame("done-more", false)
        .py(u(sp::S3))
        .text_size(u(text::SM))
        .text_color(theme::text_tertiary())
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_all_done = !this.show_all_done;
            cx.notify();
        }))
        .child(ui::icon_hover(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::text_tertiary(), theme::text_primary()))
        .child(label)
}

/// « Maintenant », en tête : combien d'agents travaillent, et ce qui t'attend hors des intentions.
fn now_row(on: bool, busy: usize, waiting: u32, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let dest = Destination::Atelier;
    let pulse = if busy > 0 { Tone::Running.solid() } else { theme::text_tertiary() };
    row_frame("now", on)
        .tooltip(ui::tooltip_keys(dest.title(), dest.keys()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
        .child(ui::icon(IconName::Pulse, 18., pulse))
        .child(div().flex_1().min_w_0().truncate().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(dest.label()))
        .when(busy > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(u(text::XS))
                    .font_weight(FontWeight::MEDIUM)
                    .font_features(theme::tabular())
                    .text_color(Tone::Running.text())
                    .child(format!("{busy} au travail")),
            )
        })
        .when(waiting > 0, |d| d.child(ui::badge(waiting)))
}

/// Mémoire, Coûts, Réglages : en bas, plus discrets.
fn nav_row(dest: Destination, on: bool, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let icon = match dest {
        Destination::Costs => IconName::Coins,
        other => other.icon(),
    };
    row_frame(dest.slug(), on)
        .py(u(7.))
        .tooltip(ui::tooltip_keys(dest.title(), dest.keys()))
        .on_click(cx.listener(move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)))
        .child(ui::icon_hover(icon, 16., if on { theme::text_primary() } else { theme::text_tertiary() }, theme::text_primary()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(u(text::CONTROL))
                .text_color(if on { theme::text_primary() } else { theme::text_secondary() })
                .child(dest.label()),
        )
}
