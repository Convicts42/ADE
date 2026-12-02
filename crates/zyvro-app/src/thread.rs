//! Le fil d'une intention : la conversation avec le manager, et ce qui s'y
//! rattache dans l'ordre du temps — plans et leurs tâches en direct, questions,
//! décisions, livraison. « Maintenant » montre ce qui ne relève d'aucune
//! intention : ce que Zyvro a fait seul, les agents au travail.
//!
//! La conversation (messages) est le contenu ; le reste (décisions tranchées,
//! permissions, travail en cours) se lit en lignes discrètes, secondaires.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::base::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Div, Entity, FontWeight, SharedString, Subscription, Window, anchored, deferred, div, px, relative};
use serde_json::json;
use zyvro_core::decision::{Decision, DecisionKind, Variant};
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::tools;
use zyvro_core::work::{Flag, Intent, IntentStatus, Lane, Message, Stage, Task};
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::actions as act;
use crate::decisions::{EVENT_TEXT_INDENT, event_icon, event_line, resolved_line, resolver};
use crate::markdown;
use crate::screens::{empty_state, mono, section_title};
use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::{View, Workspace};

/// Marges latérales de la colonne du fil et du champ.
const GUTTER: f32 = sp::S10;
/// Un message plus long que ça (en lignes estimées) se replie.
const LONG_MESSAGE_LINES: usize = 14;
/// Ce qu'on montre d'un message replié, en lignes.
const FOLDED_LINES: f32 = 10.;
/// Caractères par ligne, pour estimer la hauteur d'un message.
const CHARS_PER_LINE: usize = 90;
/// Sous cette distance du bas (px), tu lis la fin du fil : il suit ce qui arrive.
const BOTTOM_SLACK: f32 = 48.;
/// La colonne de l'accueil d'une nouvelle intention : un champ confortable, plus étroit que la lecture.
const WELCOME_WIDTH: f32 = 640.;
/// Le bilan du manager, dans la carte de livraison : ses premiers blocs.
const DELIVERY_BLOCKS: usize = 3;

/// Le champ pour écrire au manager, et ce que le fil retient entre deux
/// images : brouillons par vue, renommage en cours, menu, messages dépliés.
pub(crate) struct Composer {
    /// La vue que sert le champ.
    pub(crate) view: View,
    field: Option<Field>,
    /// Le clavier est dans un champ du fil (message ou titre) : les touches sont des lettres.
    pub(crate) focused: bool,
    field_focused: bool,
    /// Ce qui était écrit dans chaque fil quitté, retrouvé au retour.
    drafts: HashMap<View, String>,
    rename: Option<Rename>,
    /// Le menu « … » de l'en-tête est ouvert.
    menu: bool,
    /// Quand il s'est refermé (un clic hors du menu, peut-être sur « … » lui-même).
    menu_closed_at: Option<Instant>,
    /// « Abandonner » attend ta confirmation.
    confirm_drop: Option<IntentId>,
    /// Les messages longs dépliés, par intention et date.
    expanded: HashSet<(IntentId, u64)>,
}

struct Field {
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

/// Le titre d'une intention, en cours de renommage.
struct Rename {
    intent: IntentId,
    input: Entity<InputState>,
    focused: bool,
    _subscription: Subscription,
}

impl Composer {
    fn new(view: View) -> Self {
        Self {
            view,
            field: None,
            focused: false,
            field_focused: false,
            drafts: HashMap::new(),
            rename: None,
            menu: false,
            menu_closed_at: None,
            confirm_drop: None,
            expanded: HashSet::new(),
        }
    }

    /// Range le brouillon de la vue servie et lâche le champ.
    fn park(&mut self, cx: &gpui_kit::App) {
        if let Some(field) = self.field.take() {
            let text = field.input.read(cx).value().to_string();
            if text.trim().is_empty() {
                self.drafts.remove(&self.view);
            } else {
                self.drafts.insert(self.view, text);
            }
        }
    }

    fn input(&self) -> Option<&Entity<TextareaState>> {
        self.field.as_ref().map(|f| &f.input)
    }

    fn refresh_focus(&mut self) {
        self.focused = self.field_focused || self.rename.as_ref().is_some_and(|r| r.focused);
    }
}

/// Une tâche d'un plan, avec ce qui la retient.
struct PlanRow {
    task: Task,
    flag: Option<Flag>,
    /// La tâche en cours qui modifie les mêmes chemins, et lequel.
    waits_for: Option<(TaskId, String)>,
    /// L'intention est abandonnée (sa fusion, s'il y en a eu, a été annulée).
    dropped: bool,
    /// Prête, mais retenue avec toutes les autres (pause de Claude…).
    held: bool,
}

/// Ce qui se suit dans un fil.
enum Item {
    Message(Message),
    Decision(Box<Decision>),
    /// Les tâches d'un même plan, à l'heure où il a été proposé.
    Plan(u64, Vec<PlanRow>),
}

impl Item {
    fn at(&self) -> u64 {
        match self {
            Item::Message(m) => m.at,
            Item::Decision(d) => d.created_at,
            Item::Plan(at, _) => *at,
        }
    }
}

/// Le fil tel qu'il se lit : messages, décisions et plans, du plus ancien au plus récent.
fn thread_items(s: &zyvro_core::ProjectState, intent: &Intent) -> Vec<Item> {
    let mut items: Vec<Item> = intent.messages.iter().cloned().map(Item::Message).collect();
    items.extend(s.decisions.values().filter(|d| s.intent_of(d) == Some(intent.id)).map(|d| Item::Decision(Box::new(d.clone()))));
    let mut plans: BTreeMap<u64, Vec<PlanRow>> = BTreeMap::new();
    for task in intent.tasks.iter().filter_map(|t| s.tasks.get(t)) {
        let waits_for = s.overlap_blocker(task).filter(|_| task.stage == Stage::Ready && !s.in_flight(task));
        let dropped = intent.status == IntentStatus::Dropped;
        let held = crate::sidebar::idle_ready(s, task);
        plans.entry(task.created_at).or_default().push(PlanRow { task: task.clone(), flag: s.effective_flag(task), waits_for, dropped, held });
    }
    items.extend(plans.into_iter().map(|(at, tasks)| Item::Plan(at, tasks)));
    items.sort_by_key(Item::at);
    items
}

/// Les tâches que montre une décision de plan (son fait « Tâches » : « T-1, T-2 »).
fn plan_task_ids(d: &Decision) -> Vec<String> {
    d.facts.iter().find(|f| f.label == "Tâches").map(|f| f.text.split(',').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect()).unwrap_or_default()
}

/// Le budget d'un plan, par voie : « 120 k jetons + 3 $ » ; `None` s'il n'y en a pas.
fn plan_budget(rows: &[PlanRow]) -> Option<String> {
    let parts: Vec<String> = [Lane::Subscription, Lane::Api]
        .into_iter()
        .filter_map(|lane| {
            let total: u64 = rows.iter().filter(|r| r.task.lane == lane).map(|r| r.task.budget).sum();
            (total > 0).then(|| match lane {
                Lane::Subscription => format!("{} jetons", lane.format(total)),
                Lane::Api => lane.format(total),
            })
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" + "))
}

/// La teinte d'une intention dans les listes et l'en-tête.
fn intent_tone(status: IntentStatus, working: bool) -> Option<Tone> {
    match status {
        IntentStatus::Done => Some(Tone::Success),
        IntentStatus::Delivered => Some(Tone::Attention),
        IntentStatus::Dropped => None,
        _ if working => Some(Tone::Running),
        _ => None,
    }
}

/// Les chiffres d'une intention : tâches fusionnées, jetons, durée.
#[derive(Clone, Copy)]
struct Stats {
    merged: usize,
    total: usize,
    tokens: u64,
    /// De sa création à sa fin (ou à maintenant).
    duration: u64,
    finished: bool,
}

impl Stats {
    fn merged_text(&self) -> String {
        format!("{}/{} {}", self.merged, self.total, ui::plural_word(self.merged, "fusionnée"))
    }
}

/// Le fil se lit en blocs (messages, cartes) et en groupes de lignes d'événements serrées.
#[derive(Default)]
struct Rows {
    out: Vec<AnyElement>,
    events: Vec<AnyElement>,
}

impl Rows {
    fn event(&mut self, el: impl IntoElement) {
        self.events.push(el.into_any_element());
    }

    fn flush(&mut self) {
        if !self.events.is_empty() {
            let group = std::mem::take(&mut self.events);
            self.out.push(div().flex().flex_col().gap(u(sp::S2)).children(group).into_any_element());
        }
    }

    /// Ajoute un bloc ; renvoie sa place parmi les enfants du fil (pour y défiler).
    fn block(&mut self, el: impl IntoElement) -> usize {
        self.flush();
        self.out.push(el.into_any_element());
        self.out.len() - 1
    }

    fn finish(mut self) -> Vec<AnyElement> {
        self.flush();
        self.out
    }
}

impl Workspace {
    /// Prépare le champ de la vue affichée : le brouillon de la vue quittée est
    /// gardé, celui de la vue montrée revient.
    pub(crate) fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view;
        let wanted = matches!(view, View::Intent(_) | View::NewIntent);
        let composer = self.composer.get_or_insert_with(|| Composer::new(view));
        if composer.view == view && composer.field.is_some() == wanted {
            return;
        }
        composer.park(cx);
        composer.view = view;
        composer.rename = None;
        composer.menu = false;
        composer.confirm_drop = None;
        composer.field_focused = false;
        composer.refresh_focus();
        if !wanted {
            return;
        }
        let draft = composer.drafts.get(&view).cloned().unwrap_or_default();
        let (placeholder, rows) = match view {
            View::NewIntent => ("Ce que tu veux obtenir, en langage courant…", (4, 12)),
            _ => ("Écris au manager : une précision, une question, un changement de plan…", (1, 10)),
        };
        let len = draft.len();
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows.0, rows.1).submit_on_enter(true).placeholder(placeholder).default_value(draft));
        input.update(cx, |i, cx| i.set_selected_range(len..len, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                // Entrée envoie ; Maj+Entrée a déjà fait son saut de ligne.
                InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                InputEvent::Focus => this.set_field_focus(true),
                InputEvent::Blur => this.set_field_focus(false),
                _ => {}
            }
            cx.notify();
        });
        if let Some(c) = self.composer.as_mut() {
            c.field = Some(Field { input, _subscription: subscription });
        }
    }

    fn set_field_focus(&mut self, on: bool) {
        if let Some(c) = self.composer.as_mut() {
            c.field_focused = on;
            c.refresh_focus();
        }
    }

    pub(crate) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.composer.as_ref().and_then(Composer::input) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Remplit le champ (un exemple de l'accueil) et y met le curseur, à la fin.
    fn prefill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.composer.as_ref().and_then(Composer::input).cloned() else { return };
        let text = text.to_owned();
        input.update(cx, |i, cx| {
            let len = text.len();
            i.set_value(text, window, cx);
            i.set_selected_range(len..len, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    /// Envoie ce qui est écrit : un message dans le fil, ou une nouvelle intention.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = &self.composer else { return };
        let Some(input) = composer.input().cloned() else { return };
        let view = composer.view;
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let sent = match view {
            View::Intent(id) => match self.engine.call(&Actor::Human, tools::INTENT_MESSAGE, json!({ "intent": id, "text": text })) {
                Ok(_) => {
                    self.thread_scroll.scroll_to_bottom();
                    None
                }
                Err(e) => {
                    self.notify("Message refusé", &e.to_string(), cx);
                    return;
                }
            },
            View::NewIntent => match self.engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": text })) {
                Ok(out) => out["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok()),
                Err(e) => {
                    self.notify("Intention refusée", &e.to_string(), cx);
                    return;
                }
            },
            View::Screen(_) => return,
        };
        // Envoyé : le champ se vide, et son brouillon avec.
        input.update(cx, |i, cx| i.set_value("", window, cx));
        if let Some(c) = self.composer.as_mut() {
            c.drafts.remove(&view);
        }
        if let Some(id) = sent {
            self.select_intent(id, window, cx);
        }
        cx.notify();
    }

    fn revert_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        self.confirm_revert = None;
        self.agents.revert_intent(id);
        self.notify("Annulation des fusions", "Zyvro annule les fusions de cette intention dans la branche principale ; le résultat arrive dans le fil.", cx);
    }

    fn drop_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            c.confirm_drop = None;
        }
        match self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" })) {
            Ok(_) => self.notify("Intention abandonnée", "Ses tâches ne seront pas lancées. Son fil reste lisible.", cx),
            Err(e) => self.notify("Refusé", &e.to_string(), cx),
        }
    }

    // -----------------------------------------------------------------------
    // Renommage et menu de l'en-tête
    // -----------------------------------------------------------------------

    fn start_rename(&mut self, id: IntentId, current: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.commit_rename(true, window, cx),
                InputEvent::Focus => {
                    if let Some(c) = this.composer.as_mut() {
                        if let Some(r) = c.rename.as_mut() {
                            r.focused = true;
                        }
                        c.refresh_focus();
                    }
                }
                // Cliquer ailleurs garde le nouveau titre, comme Entrée.
                InputEvent::Blur => this.commit_rename(false, window, cx),
                _ => {}
            }
            cx.notify();
        });
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        if let Some(c) = self.composer.as_mut() {
            c.menu = false;
            c.rename = Some(Rename { intent: id, input, focused: true, _subscription: subscription });
            c.refresh_focus();
        }
        cx.notify();
    }

    /// Enregistre le nouveau titre ; `refocus` : rend le clavier à la fenêtre.
    fn commit_rename(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.composer.as_mut().and_then(|c| c.rename.take()) else { return };
        if let Some(c) = self.composer.as_mut() {
            c.refresh_focus();
        }
        let title = rename.input.read(cx).value().trim().to_owned();
        let current = self.engine.read(|s| s.intents.get(&rename.intent).map(Intent::title));
        if !title.is_empty() && current.is_some_and(|c| c != title)
            && let Err(e) = self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": rename.intent, "title": title }))
        {
            self.notify("Renommage refusé", &e.to_string(), cx);
        }
        if refocus {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            c.rename = None;
            c.refresh_focus();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            // Le clic sur « … » qui vient de fermer le menu ne le rouvre pas.
            let just_closed = c.menu_closed_at.is_some_and(|at| at.elapsed() < Duration::from_millis(250));
            c.menu = !c.menu && !just_closed;
        }
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut().filter(|c| c.menu) {
            c.menu = false;
            c.menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Le fil
    // -----------------------------------------------------------------------

    /// `beside` : l'avancement (ou la revue) est montré à côté ; le fil est
    /// étroit, ses plans restent compacts.
    pub(crate) fn render_thread(&mut self, id: IntentId, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let open_task = self.review.as_ref().map(|r| r.task);
        let agents = self.agents.agents();
        // Archivée : relue depuis le journal, en lecture seule.
        let archived = self.archived.as_ref().filter(|(a, _)| *a == id).map(|(_, st)| st.is_some());
        if archived == Some(false) {
            return empty_state(IconName::Clock, None, "Lecture du journal…", "Cette intention a quitté la mémoire : son fil se relit depuis le journal du projet.").into_any_element();
        }
        let archived = archived.unwrap_or(false);
        let data = self.read(|s| {
            let intent = s.intents.get(&id)?.clone();
            let items = thread_items(s, &intent);
            // Tout ce que l'intention a coûté (manager et relectures compris), comme dans l'histoire.
            let mut totals = s.costs.intents.get(&intent.id).copied().unwrap_or_default();
            if let Some(c) = s.chapters.get(&intent.id) {
                totals.merge(&c.totals);
            }
            let titles: BTreeMap<_, _> = s.tasks.values().map(|t| (t.id, t.title.clone())).collect();
            let merged = intent.tasks.iter().filter(|t| s.tasks.get(t).is_none_or(|t| t.stage == Stage::Merged)).count();
            // La décision qui reçoit les touches : la même que celle que lit le clavier.
            let keys = s.open_decisions().find(|d| s.intent_of(d) == Some(intent.id)).map(|d| d.id);
            let stats = Stats {
                merged,
                total: intent.tasks.len(),
                tokens: totals.tokens.billable(),
                duration: intent.finished_at.unwrap_or(now).saturating_sub(intent.created_at),
                finished: intent.finished_at.is_some(),
            };
            Some((intent, items, titles, stats, keys))
        });
        let blocker = self.agents.start_blocker();
        let Some((intent, mut items, titles, stats, keys)) = data else {
            return empty_state(IconName::Info, None, "Intention introuvable", "Elle n’est ni en mémoire ni dans le journal de ce projet.").into_any_element();
        };
        let manager = agents.iter().find(|a| a.kind == AgentKind::Manager && a.target == id.to_string()).cloned();
        let sessions: BTreeMap<String, AgentInfo> =
            agents.iter().filter(|a| a.kind != AgentKind::Manager).map(|a| (a.target.clone(), a.clone())).collect();

        // Du nouveau dans le fil : on descend le voir, si tu lisais déjà la fin.
        // (Le manager qui finit quand sa réponse arrive : deux mesures distinctes, pas une somme égale.)
        let seen = (self.view, items.len() * 2 + usize::from(manager.is_some()));
        if self.thread_seen != Some(seen) {
            let same_thread = self.thread_seen.is_some_and(|(v, _)| v == self.view);
            let (offset, max) = (self.thread_scroll.offset(), self.thread_scroll.max_offset());
            let at_bottom = -offset.y >= max.y - px(BOTTOM_SLACK);
            self.thread_seen = Some(seen);
            if !same_thread || at_bottom {
                self.thread_scroll.scroll_to_bottom();
            }
        }

        // Une pause qui retient tout : chaque tâche prête la montre, et le fil dit pourquoi.
        let mut stuck: Vec<String> = Vec::new();
        for item in items.iter_mut() {
            if let Item::Plan(_, rows) = item {
                for row in rows.iter_mut() {
                    row.held = row.held && blocker.is_some() && !row.dropped;
                    if row.held {
                        stuck.push(row.task.id.to_string());
                    }
                }
            }
        }

        // Chaque plan ouvert se lance depuis la carte de ses tâches (la dernière qui en montre une).
        let mut attached: HashMap<usize, &Decision> = HashMap::new();
        for item in &items {
            if let Item::Decision(d) = item
                && d.is_open()
                && d.kind == DecisionKind::Plan
            {
                let ids = plan_task_ids(d);
                let host = items.iter().rposition(|i| matches!(i, Item::Plan(_, rows) if rows.iter().any(|r| ids.contains(&r.task.id.to_string()))));
                if let Some(host) = host {
                    attached.insert(host, d);
                }
            }
        }
        let attached_ids: HashSet<DecisionId> = attached.values().map(|d| d.id).collect();
        let bilan = intent.messages.iter().rev().find(|m| m.from == Actor::Manager).map(|m| m.text.clone());

        let mut rows = Rows::default();
        // Ce qui t'attend ici : combien, et où défiler pour le voir.
        let mut waiting: Vec<(usize, String)> = Vec::new();
        // Les permissions déjà traitées : une ligne qui les compte, dépliable.
        let mut noise: Vec<&Decision> = Vec::new();
        for (ix, item) in items.iter().enumerate() {
            if let Item::Decision(d) = item
                && !d.is_open()
                && d.kind.is_permission()
            {
                noise.push(d);
                continue;
            }
            self.flush_noise(&mut noise, &mut rows, now, cx);
            match item {
                Item::Message(m) if matches!(m.from, Actor::Human | Actor::Manager) => {
                    rows.block(self.message_row(id, m, now, cx));
                }
                Item::Message(m) => rows.event(event_line(event_icon(IconName::Cube, theme::text_tertiary()), markdown::plain_text(&m.text))),
                Item::Decision(d) if attached_ids.contains(&d.id) => {}
                Item::Decision(d) if d.kind == DecisionKind::Delivery && d.is_open() => {
                    let at = rows.block(self.delivery_card(d, stats, bilan.as_deref(), keys == Some(d.id), cx));
                    waiting.push((at, d.kind.label().to_owned()));
                }
                Item::Decision(d) if d.kind == DecisionKind::Delivery => {
                    rows.block(delivery_done(d, stats, now));
                }
                Item::Decision(d) if d.kind == DecisionKind::Plan && d.is_open() => {
                    let at = rows.block(self.plan_banner(d, keys == Some(d.id), beside, cx));
                    waiting.push((at, d.title.clone()));
                }
                Item::Decision(d) if d.is_open() => {
                    let title = d.task.and_then(|t| titles.get(&t).cloned());
                    let at = rows.block(self.decision_card(d, title, keys == Some(d.id), now, cx));
                    waiting.push((at, d.title.clone()));
                }
                Item::Decision(d) => rows.event(resolved_line(d, now)),
                Item::Plan(_, tasks) => {
                    let decision = attached.get(&ix).copied();
                    let card = self.plan_card(tasks, decision, decision.is_some_and(|d| keys == Some(d.id)), beside, &sessions, open_task, now, cx);
                    let at = rows.block(card);
                    if let Some(d) = decision {
                        waiting.push((at, d.kind.label().to_owned()));
                    }
                }
            }
        }
        self.flush_noise(&mut noise, &mut rows, now, cx);
        if let Some(b) = blocker.as_ref().filter(|_| !stuck.is_empty()) {
            rows.block(self.held_bar(&stuck, b, beside, cx));
        }
        if let Some(m) = &manager {
            rows.event(event_line(
                ui::running_dot("manager-working", true),
                format!("Le manager lit le fil et prépare sa réponse · {} · {} jetons", ui::elapsed(now.saturating_sub(m.started_at)), zyvro_core::cost::format_tokens(m.tokens)),
            ));
            if let Some(step) = m.step() {
                rows.event(step_row(&step.text));
            }
        } else if intent.awaits_manager() {
            let why = if self.agents.paused() { "les agents sont suspendus" } else { "il répond dès qu’il est libre, ou quand Codex sort de sa pause" };
            rows.event(event_line(event_icon(IconName::Clock, theme::text_tertiary()), format!("En attente du manager : {why}")));
        }
        let rows = rows.finish();

        let header = self.thread_header(&intent, stats, archived, manager.is_some() || !sessions.is_empty(), beside, cx);
        let composer = if archived {
            closed_note("Archivée : ce fil est relu depuis le journal, en lecture seule. Pour y donner une suite, décris-la dans une nouvelle intention.")
        } else if intent.status == IntentStatus::Dropped {
            closed_note("Intention abandonnée : son fil reste lisible, ses tâches ne seront pas lancées.")
        } else {
            let hint = if manager.is_some() {
                "Le manager lira ton message dès qu’il aura fini."
            } else if intent.status == IntentStatus::Done {
                "Entrée pour envoyer · une suite rouvre la discussion avec le manager"
            } else {
                "Entrée pour envoyer · Maj+Entrée pour aller à la ligne"
            };
            self.composer_box(hint, "Envoyer", waiting_bar(&waiting, cx), cx)
        };

        let body = div()
            .id("thread")
            .flex()
            .flex_col()
            .items_center()
            .gap(u(sp::S7))
            .px(u(GUTTER))
            .py(u(sp::S9))
            .children(rows.into_iter().map(|row| div().w_full().max_w(u(size::READING)).child(row)));

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(ui::scroll_y("thread-scrollbar", &self.thread_scroll, body))
            .child(composer)
            .into_any_element()
    }

    fn flush_noise(&self, noise: &mut Vec<&Decision>, rows: &mut Rows, now: u64, cx: &mut Context<Self>) {
        if noise.is_empty() {
            return;
        }
        if self.show_noise {
            for d in noise.iter() {
                rows.event(resolved_line(d, now));
            }
        }
        rows.event(noise_line(noise, self.show_noise, cx));
        noise.clear();
    }

    /// L'en-tête : titre (renommable), statut, chiffres, et le menu « … ».
    fn thread_header(&mut self, intent: &Intent, stats: Stats, archived: bool, working: bool, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = intent.id;
        let title = intent.title();
        let closed = intent.status.is_closed();
        let can_revert = stats.merged > 0 && intent.status != IntentStatus::Dropped && !archived;
        let can_drop = !closed && stats.merged == 0 && !archived;
        let composer = self.composer.as_ref();
        let renaming = composer.and_then(|c| c.rename.as_ref()).filter(|r| r.intent == id).map(|r| r.input.clone());
        let menu_open = composer.is_some_and(|c| c.menu);
        let confirm_drop = composer.is_some_and(|c| c.confirm_drop == Some(id));

        let mut meta: Vec<String> = Vec::new();
        if stats.total > 0 {
            meta.push(stats.merged_text());
        }
        if stats.tokens > 0 {
            meta.push(format!("{} jetons", zyvro_core::cost::format_tokens(stats.tokens)));
        }
        meta.push(if stats.finished { format!("en {}", ui::elapsed(stats.duration)) } else { format!("depuis {}", ui::elapsed(stats.duration)) });

        let full_text = {
            let t = intent.text.trim();
            if t.chars().count() > 400 { t.chars().take(399).collect::<String>() + "…" } else { t.to_owned() }
        };
        let title_el = match renaming {
            Some(input) => div()
                .flex_1()
                .min_w_0()
                .key_context("Composer")
                .on_action(cx.listener(|this, _: &act::Close, w, cx| this.cancel_rename(w, cx)))
                .child(ui::input_frame(true, false).px(u(sp::S4)).py(u(sp::S2)).text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child(Input::new(&input)))
                .into_any_element(),
            None => {
                let current = title.clone();
                div()
                    .id("thread-title")
                    .flex()
                    .items_center()
                    .gap(u(sp::S3))
                    .min_w_0()
                    .group(ui::HOVER)
                    .when(!archived, |t| {
                        t.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| this.start_rename(id, current.clone(), w, cx)))
                    })
                    .tooltip(ui::tooltip(full_text))
                    .child(div().min_w_0().truncate().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(title.clone()))
                    .when(!archived, |t| t.child(ui::icon_hover(IconName::Edit, 12., theme::transparent(), theme::text_tertiary())))
                    .into_any_element()
            }
        };

        let menu = menu_open.then(|| {
            let current = title.clone();
            div().absolute().top(u(size::CONTROL_SM + sp::S2)).right_0().child(deferred(
                anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(sp::S4)).child(
                    ui::menu(
                        [
                            Some(
                                ui::menu_item("thread-menu-rename", IconName::Edit, "Renommer", false)
                                    .on_click(cx.listener(move |this, _, w, cx| this.start_rename(id, current.clone(), w, cx)))
                                    .into_any_element(),
                            ),
                            can_revert.then(|| {
                                ui::menu_item("thread-menu-revert", IconName::Undo, "Annuler les fusions", true)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_menu(cx);
                                        this.confirm_revert = Some(id);
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }),
                            can_drop.then(|| {
                                ui::menu_item("thread-menu-drop", IconName::Close, "Abandonner", true)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_menu(cx);
                                        if let Some(c) = this.composer.as_mut() {
                                            c.confirm_drop = Some(id);
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }),
                        ]
                        .into_iter()
                        .flatten(),
                    )
                    .id("thread-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx))),
                ),
            ))
        });

        let top = div()
            .flex()
            .items_center()
            .gap(u(sp::S5))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(u(sp::S1))
                    .child(title_el)
                    .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).truncate().child(meta.join(" · "))),
            )
            .child(ui::pill(ui::capitalize(intent.status.label()), intent_tone(intent.status, working), true))
            .when(archived, |h| h.child(ui::pill("Archivée", None, true)))
            .when(!archived, |h| {
                h.child(
                    div()
                        .relative()
                        .flex_none()
                        .child(ui::icon_button("thread-menu-button", IconName::More, "Plus d’actions").on_click(cx.listener(|this, _, _, cx| this.toggle_menu(cx))))
                        .children(menu),
                )
            });

        let confirm_revert = (self.confirm_revert == Some(id)).then(|| {
            banner_with_actions(
                ui::banner(
                    Tone::Danger,
                    IconName::Undo,
                    "Annuler les fusions de cette intention ?",
                    Some(
                        format!(
                            "Un commit défait {} dans la branche principale. Ses agents s’arrêtent et elle est abandonnée ; son travail reste dans l’historique Git.",
                            if stats.merged > 1 { format!("ses {} fusions", stats.merged) } else { "sa fusion".to_owned() }
                        )
                        .into(),
                    ),
                ),
                [
                    ui::button("intent-revert-yes", "Annuler les fusions", ButtonKind::Danger, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.revert_intent(id, cx)))
                        .into_any_element(),
                    ui::button("intent-revert-no", "Garder", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_revert = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                ],
                stacked,
            )
        });
        let confirm_drop = confirm_drop.then(|| {
            banner_with_actions(
                ui::banner(Tone::Danger, IconName::Close, "Abandonner cette intention ?", Some("Ses tâches ne seront pas lancées ; son fil reste lisible.".into())),
                [
                    ui::button("intent-drop-yes", "Abandonner", ButtonKind::Danger, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.drop_intent(id, cx)))
                        .into_any_element(),
                    ui::button("intent-drop-no", "Garder", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(c) = this.composer.as_mut() {
                                c.confirm_drop = None;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ],
                stacked,
            )
        });

        div()
            .flex_none()
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S5))
                    .w_full()
                    .max_w(u(size::READING))
                    .mx_auto()
                    .px(u(GUTTER))
                    .py(u(sp::S6))
                    .child(top)
                    .children(confirm_revert)
                    .children(confirm_drop),
            )
            .into_any_element()
    }

    pub(crate) fn render_new_intent(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let working: HashSet<String> = self.agents.agents().iter().map(|a| a.target.clone()).collect();
        let recent: Vec<(IntentId, String, IntentStatus, u64, bool)> = self.engine.read(|s| {
            let mut all: Vec<&Intent> = s.intents.values().collect();
            all.sort_by_key(|i| std::cmp::Reverse(i.created_at));
            all.into_iter()
                .take(3)
                .map(|i| {
                    let busy = working.contains(&i.id.to_string()) || i.tasks.iter().any(|t| working.contains(&t.to_string()));
                    (i.id, i.title(), i.status, i.created_at, busy)
                })
                .collect()
        });
        let examples: [(IconName, &str, &str); 3] = [
            (IconName::Flask, "Ajoute des tests à…", "Ajoute des tests à "),
            (IconName::Edit, "Corrige…", "Corrige "),
            (IconName::Question, "Explique-moi…", "Explique-moi "),
        ];
        let field = self.composer_field("Entrée pour envoyer · Maj+Entrée pour aller à la ligne", "Envoyer au manager", true, cx);

        let content = div()
            .flex()
            .flex_col()
            .gap(u(sp::S7))
            .w_full()
            .max_w(u(WELCOME_WIDTH))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S4))
                    .child(ui::tile(IconName::Sparkle, sp::S11, 20., Some(Tone::Accent)))
                    .child(div().pt(u(sp::S2)).text_size(u(text::LG)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child("Que veux-tu obtenir ?"))
                    .child(
                        div()
                            .text_size(u(text::BASE))
                            .line_height(relative(leading::NORMAL))
                            .text_color(theme::text_secondary())
                            .child("Décris le résultat en langage courant : le manager te propose un plan, les sessions le réalisent, tu valides la livraison."),
                    ),
            )
            .child(field)
            .child(div().flex().flex_wrap().gap(u(sp::S3)).children(examples.into_iter().enumerate().map(|(i, (icon, label, fill))| {
                div()
                    .id(("example", i))
                    .flex()
                    .items_center()
                    .gap(u(sp::S3))
                    .h(u(size::CONTROL))
                    .px(u(sp::S5))
                    .rounded(u(radius::MD))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_raised())
                    .text_size(u(text::SM))
                    .text_color(theme::text_secondary())
                    .cursor_pointer()
                    .group(ui::HOVER)
                    .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_default()).text_color(theme::text_primary()))
                    .active(|s| s.bg(theme::bg_active()))
                    .on_click(cx.listener(move |this, _, w, cx| this.prefill(fill, w, cx)))
                    .child(ui::icon_hover(icon, 14., theme::text_tertiary(), theme::text_primary()))
                    .child(label)
            })))
            .when(!recent.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S2))
                        .pt(u(sp::S5))
                        .child(div().pb(u(sp::S2)).child(ui::label("Dernières intentions")))
                        .children(recent.into_iter().map(|(intent, title, status, at, busy)| {
                            let lead = if busy && !status.is_closed() { ui::Lead::Running } else { ui::Lead::Dot(intent_tone(status, false)) };
                            ui::list_row(SharedString::from(format!("recent-{intent}")), lead, title, false)
                                .child(div().flex_none().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(format!("{} · {}", ui::capitalize(status.label()), ui::ago(at, now))))
                                .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
                        })),
                )
            });

        div()
            .id("new-intent")
            .size_full()
            .overflow_y_scroll()
            .child(div().min_h_full().flex().flex_col().items_center().justify_center().px(u(GUTTER)).py(u(sp::S11)).child(content))
            .into_any_element()
    }

    /// Le champ et sa ligne d'aide ; `large` : l'accueil (le champ est le sujet de la page).
    fn composer_field(&self, hint: &str, send: &str, large: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(composer) = &self.composer else { return div().into_any_element() };
        let Some(input) = composer.input() else { return div().into_any_element() };
        let empty = input.read(cx).value().trim().is_empty();
        let send_button = if empty {
            ui::button_disabled("composer-send", send.to_owned(), ButtonKind::Primary, true).tooltip(ui::tooltip("Écris d’abord ton message"))
        } else {
            ui::button("composer-send", send.to_owned(), ButtonKind::Primary, Some("⏎"), true).on_click(cx.listener(|this, _, w, cx| this.send(w, cx)))
        };
        div()
            .id("composer")
            .key_context("Composer")
            .on_action(cx.listener(|this, _: &act::Close, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .flex()
            .flex_col()
            .gap(u(sp::S4))
            .child(
                ui::input_frame(composer.field_focused, false)
                    .px(u(if large { sp::S6 } else { sp::S5 }))
                    .py(u(if large { sp::S5 } else { sp::S4 }))
                    .when(large, |f| f.rounded(u(radius::LG)))
                    .line_height(relative(leading::NORMAL))
                    .child(Textarea::new(input)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .child(div().flex_1().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(hint.to_owned()))
                    .child(send_button),
            )
            .into_any_element()
    }

    /// Le bas du fil : ce qui t'attend (épinglé), puis le champ.
    fn composer_box(&self, hint: &str, send: &str, waiting: Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .border_t_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_panel())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S4))
                    .w_full()
                    .max_w(u(size::READING))
                    .mx_auto()
                    .px(u(GUTTER))
                    .py(u(sp::S6))
                    .children(waiting)
                    .child(self.composer_field(hint, send, false, cx)),
            )
            .into_any_element()
    }

    fn message_row(&self, intent: IntentId, m: &Message, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let human = m.from == Actor::Human;
        let key = (intent, m.at);
        let long = markdown::estimated_lines(&m.text, CHARS_PER_LINE) > LONG_MESSAGE_LINES;
        let expanded = self.composer.as_ref().is_some_and(|c| c.expanded.contains(&key));
        let body = div()
            .text_size(u(text::BASE))
            .line_height(relative(leading::RELAXED))
            .when(long && !expanded, |b| b.max_h(u(FOLDED_LINES * text::BASE * leading::RELAXED)).overflow_hidden())
            .child(markdown::render(format!("msg-{intent}-{}", m.at), &m.text));
        let fold = long.then(|| {
            div()
                .id(SharedString::from(format!("fold-{intent}-{}", m.at)))
                .flex()
                .items_center()
                .gap(u(sp::S2))
                .text_size(u(text::XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(Tone::Accent.text())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::text_link()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(c) = this.composer.as_mut()
                        && !c.expanded.remove(&key)
                    {
                        c.expanded.insert(key);
                    }
                    cx.notify();
                }))
                .when(!expanded, |f| f.child(ui::icon(IconName::ChevronDown, 12., Tone::Accent.text())))
                .child(if expanded { "Replier" } else { "Afficher tout" })
        });
        let when = div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(ui::ago(m.at, now));
        if human {
            // Toi : à droite, dans une bulle.
            div()
                .flex()
                .flex_col()
                .items_end()
                .gap(u(sp::S2))
                .child(div().flex().items_center().gap(u(sp::S3)).child(when).child(div().text_size(u(text::XS)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_secondary()).child("Toi")))
                .child(
                    div()
                        .max_w(relative(0.85))
                        .flex()
                        .flex_col()
                        .gap(u(sp::S3))
                        .px(u(sp::S6))
                        .py(u(sp::S5))
                        .rounded(u(radius::XL))
                        .bg(theme::bg_raised())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .child(body)
                        .children(fold),
                )
                .into_any_element()
        } else {
            // Le manager : à plein texte, sa marque discrète au-dessus.
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .child(div().flex().items_center().gap(u(sp::S4)).child(ui::identity_mark(Identity::Gpt, "Manager")).child(when))
                .child(body)
                .children(fold)
                .into_any_element()
        }
    }

    /// Des tâches prêtes qui ne démarrent pas : pourquoi, et quoi faire.
    fn held_bar(&self, stuck: &[String], blocker: &zyvro_engine::StartBlocker, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let who = match stuck {
            [one] => format!("{one} est prête mais ne démarre pas"),
            many => format!("{} sont prêtes mais ne démarrent pas", many.join(", ")),
        };
        let mut buttons: Vec<AnyElement> = Vec::new();
        if blocker.needs_git {
            buttons.push(
                ui::button("held-git-init", "Initialiser Git ici", ButtonKind::Primary, None, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agents.init_git();
                        this.notify("Initialisation de Git", "Premier commit de ce que le .gitignore garde ; les tâches prêtes partent ensuite. Le résultat arrive dans « Maintenant ».", cx);
                    }))
                    .into_any_element(),
            );
        }
        if blocker.below_limit {
            buttons.push(
                ui::button("held-continue", "Continuer jusqu’à la limite", ButtonKind::Primary, None, true)
                    .on_click(cx.listener(|this, _, _, cx| match this.engine.call(&Actor::Human, tools::POLICY_SET, json!({ "pause_at": 100 })) {
                        Ok(_) => this.notify("Sessions relancées", "Le seuil de pause est à la limite : les tâches prêtes partent. Tu peux le redescendre dans les Réglages.", cx),
                        Err(e) => this.notify("Refusé", &e.to_string(), cx),
                    }))
                    .into_any_element(),
            );
        }
        buttons.push(
            ui::button("held-settings", "Réglages", ButtonKind::Ghost, None, true)
                .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::Navigate(zyvro_core::Destination::Settings), w, cx)))
                .into_any_element(),
        );
        banner_with_actions(ui::banner(Tone::Attention, IconName::Pause, who, Some(blocker.long.clone().into())), buttons, stacked).into_any_element()
    }

    /// Un plan à lancer dont les tâches ne sont pas (plus) dans le fil : un bandeau.
    fn plan_banner(&self, d: &Decision, keys: bool, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let budget = d.facts.iter().find(|f| f.label == "Budget").map(|f| f.text.trim().to_owned()).filter(|b| !b.is_empty());
        let body = match budget {
            Some(b) => format!("Budget {b}. Lance-le, ou écris au manager pour l’ajuster."),
            None => "Lance-le, ou écris au manager pour l’ajuster.".to_owned(),
        };
        let banner = ui::banner(Tone::Attention, IconName::Play, d.title.clone(), Some(body.into())).when(keys, |b| b.border_color(theme::focus_ring()));
        banner_with_actions(banner, self.plan_actions(d, keys, cx), stacked).into_any_element()
    }

    /// Les réponses à un plan : « Lancer le plan », « Ajuster » (le champ), puis le reste.
    fn plan_actions(&self, d: &Decision, keys: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = d.id;
        let button = |a: &zyvro_core::decision::DecisionAction, cx: &mut Context<Self>| {
            let answer = a.id.clone();
            ui::button(SharedString::from(format!("{id}-{}", a.id)), a.label.clone(), ButtonKind::from(a.variant), a.key.as_deref().filter(|_| keys), true)
                .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
                .into_any_element()
        };
        let mut out: Vec<AnyElement> = d.actions.iter().filter(|a| a.variant == Variant::Primary).map(|a| button(a, cx)).collect();
        out.push(
            ui::button(SharedString::from(format!("{id}-adjust")), "Ajuster", ButtonKind::Secondary, None, true)
                .tooltip(ui::tooltip("Écris au manager ce qu’il faut changer"))
                .on_click(cx.listener(|this, _, w, cx| {
                    this.thread_scroll.scroll_to_bottom();
                    this.focus_composer(w, cx);
                }))
                .into_any_element(),
        );
        out.extend(d.actions.iter().filter(|a| a.variant != Variant::Primary).map(|a| button(a, cx)));
        out
    }

    /// Un plan : ses tâches en direct (un clic ouvre la revue à côté), son budget,
    /// et ses réponses tant qu'il attend d'être lancé. `compact` : le fil est
    /// étroit (avancement ou revue à côté) — titres et états seulement.
    #[allow(clippy::too_many_arguments)]
    fn plan_card(
        &self,
        tasks: &[PlanRow],
        decision: Option<&Decision>,
        keys: bool,
        compact: bool,
        sessions: &BTreeMap<String, AgentInfo>,
        open: Option<TaskId>,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = tasks.len();
        let proposed = tasks.iter().all(|row| row.task.stage == Stage::Draft);
        let merged = tasks.iter().filter(|r| r.task.stage == Stage::Merged).count();
        let title = if decision.is_some() {
            "Plan à lancer"
        } else if proposed {
            "Plan proposé"
        } else {
            "Plan"
        };
        let mut meta = vec![ui::plural(n, "tâche")];
        if proposed {
            if let Some(b) = plan_budget(tasks) {
                meta.push(format!("budget {b}"));
            }
        } else {
            meta.push(format!("{merged}/{n} {}", ui::plural_word(merged, "fusionnée")));
        }
        let tone = if decision.is_some() { Some(Tone::Attention) } else if n > 0 && merged == n { Some(Tone::Success) } else { None };
        let card = match decision {
            Some(_) => ui::card_tone(Tone::Attention),
            None => ui::card(),
        };
        card.flex()
            .flex_col()
            .when(keys, |c| c.border_color(theme::focus_ring()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .px(u(sp::S6))
                    .pt(u(sp::S5))
                    .pb(u(sp::S3))
                    .child(ui::icon(IconName::Layers, 14., tone.map_or(theme::text_tertiary(), Tone::text)))
                    .child(div().flex_none().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().flex_1().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(meta.join(" · "))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .px(u(sp::S2))
                    .pb(u(sp::S2))
                    .children(tasks.iter().map(|row| task_row(row, sessions.get(&row.task.id.to_string()), open == Some(row.task.id), compact, now, cx))),
            )
            .when_some(decision, |c, d| {
                c.child(
                    div()
                        .px(u(sp::S6))
                        .py(u(sp::S5))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .child(ui::actions(self.plan_actions(d, keys, cx))),
                )
            })
            .into_any_element()
    }

    /// La livraison à valider : le résultat, ce qu'elle a demandé, et la réponse.
    fn delivery_card(&self, d: &Decision, stats: Stats, bilan: Option<&str>, keys: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id;
        let blocks = bilan.map(markdown::parse).unwrap_or_default();
        let more = blocks.len() > DELIVERY_BLOCKS;
        let shown = &blocks[..blocks.len().min(DELIVERY_BLOCKS)];
        // Ce que les faits disent en plus des tâches : savoir ajouté, tes décisions.
        let extra: Vec<(String, String)> = d
            .facts
            .iter()
            .filter(|f| matches!(f.label.as_str(), "Savoir ajouté" | "Tes décisions" | "Plus anciennes"))
            .map(|f| (f.label.clone(), f.text.clone()))
            .collect();
        let task_titles: Vec<(String, String)> = d
            .facts
            .iter()
            .filter_map(|f| f.label.split_once(" · ").filter(|(t, _)| t.starts_with("T-")).map(|(t, title)| (t.to_owned(), title.to_owned())))
            .collect();

        let stat = |label: &str, value: String| {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(label.to_owned()))
                .child(div().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).font_features(theme::tabular()).child(value))
        };
        let actions = ui::actions(d.actions.iter().map(|a| {
            let answer = a.id.clone();
            // « Revenir sur l'intention » se dit maintenant « Annuler les fusions ».
            let label = if a.id.starts_with("revert/") { "Annuler les fusions".to_owned() } else { a.label.clone() };
            ui::button(SharedString::from(format!("{id}-{}", a.id)), label, ButtonKind::from(a.variant), a.key.as_deref().filter(|_| keys), false)
                .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
        }));

        ui::card_tone(Tone::Success)
            .flex()
            .flex_col()
            .gap(u(sp::S6))
            .p(u(sp::S7))
            .when(keys, |c| c.border_color(theme::focus_ring()))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(u(sp::S5))
                    .child(ui::tile(IconName::Check, size::CONTROL, 16., Some(Tone::Success)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(u(sp::S1))
                            .child(div().text_size(u(text::XS)).font_weight(FontWeight::SEMIBOLD).text_color(Tone::Success.text()).child("Livraison"))
                            .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child("Le travail est livré"))
                            .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child("Valide pour clore l’intention, ou écris au manager pour une suite.")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(u(sp::S9))
                    .gap_y(u(sp::S4))
                    .child(stat("Tâches", stats.merged_text()))
                    .child(stat("Durée", ui::elapsed(stats.duration)))
                    .when(stats.tokens > 0, |r| r.child(stat("Jetons", zyvro_core::cost::format_tokens(stats.tokens)))),
            )
            .when(!shown.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S3))
                        .child(ui::label("Résultat"))
                        .child(div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(markdown::render_blocks(format!("{id}-bilan"), shown)))
                        .when(more, |c| c.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child("Le bilan complet du manager est plus haut dans le fil."))),
                )
            })
            .when(!task_titles.is_empty(), |c| {
                c.child(div().flex().flex_col().gap(u(sp::S2)).children(task_titles.into_iter().map(|(task, title)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .text_size(u(text::SM))
                        .child(ui::icon(IconName::Check, 12., Tone::Success.text()))
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .child(mono(task).text_size(u(text::XXS)))
                })))
            })
            .children(extra.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S2))
                    .child(ui::label(&label))
                    .child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(value))
            }))
            .child(actions)
            .into_any_element()
    }

    pub(crate) fn render_atelier(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let (open, history) = self.engine.read(|s| {
            let open: Vec<Decision> = s.open_decisions().filter(|d| s.intent_of(d).is_none()).cloned().collect();
            let mut history: Vec<(u64, AnyElementSource)> = s.notices.iter().map(|n| (n.at, AnyElementSource::Notice(n.text.clone()))).collect();
            history.extend(
                s.decisions
                    .values()
                    .filter(|d| !d.is_open() && s.intent_of(d).is_none())
                    .map(|d| (d.resolution.as_ref().map_or(d.created_at, |r| r.at), AnyElementSource::Decision(Box::new(d.clone())))),
            );
            history.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
            history.truncate(40);
            (open, history)
        });
        let first = open.first().map(|d| d.id);
        let paused = self.agents.paused();
        let now_sections = self.render_now(cx);
        let branch = self.snapshot.branch.clone().unwrap_or_else(|| "Ta branche".to_owned());
        let (follow_text, follow_tone, follow_button) = match self.agents.main_follow() {
            None | Some(git::Follow::UpToDate) | Some(git::Follow::Advanced(_)) => {
                (format!("{branch} a tout le travail de Zyvro."), Some(Tone::Success), false)
            }
            Some(git::Follow::Dirty(n)) => (
                format!("{} de Zyvro attendent : ton dossier a des modifications non commitées. {branch} suivra dès qu’il sera propre.", ui::plural(n as usize, "commit")),
                Some(Tone::Attention),
                true,
            ),
            Some(git::Follow::Diverged(_)) => (
                format!("Tu as commité sur {branch} : Zyvro intègre ton travail à sa branche, puis {branch} la suit."),
                None,
                true,
            ),
            Some(git::Follow::Detached) => (
                "Ton dossier n’est sur aucune de tes branches : la branche de Zyvro attend que tu reviennes sur la tienne.".to_owned(),
                Some(Tone::Attention),
                false,
            ),
            Some(git::Follow::Failed(e)) => (format!("{branch} n’a pas pu suivre la branche de Zyvro : {e}"), Some(Tone::Danger), true),
        };
        let follow_card = ui::card()
            .flex()
            .items_center()
            .gap(u(sp::S5))
            .px(u(sp::S7))
            .py(u(sp::S5))
            .child(ui::dot(follow_tone, true))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(u(text::SM))
                    .line_height(relative(leading::NORMAL))
                    .child(follow_text)
                    .child(
                        div()
                            .text_size(u(text::XS))
                            .text_color(theme::text_tertiary())
                            .child("Zyvro fusionne et vérifie sur sa branche zyvro/integration, dans son propre dossier ; la tienne suit quand ton dossier est propre."),
                    ),
            )
            .when(follow_button, |c| {
                c.child(
                    ui::button("follow-now", "Suivre maintenant", ButtonKind::Secondary, None, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.agents.follow_now();
                            this.notify("Branche du projet", "Zyvro essaie de la faire suivre maintenant.", cx);
                        })),
                )
            });

        div()
            .flex()
            .flex_col()
            .gap(u(sp::S9))
            .when(paused, |page| {
                page.child(ui::banner(
                    Tone::Attention,
                    IconName::Pause,
                    "Les agents sont suspendus",
                    Some("Ceux qui travaillent finissent, aucun autre ne part. La palette les reprend : « Suspendre ou reprendre les agents ».".into()),
                ))
            })
            .when(!open.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S6))
                        .child(section_title("Ce qui t’attend ici", Some(open.len())))
                        .children(open.iter().map(|d| self.decision_card(d, None, first == Some(d.id), now, cx))),
                )
            })
            .children(now_sections)
            .child(div().flex().flex_col().gap(u(sp::S5)).child(section_title("Ta branche", None)).child(follow_card))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S2))
                    .child(div().pb(u(sp::S3)).child(section_title("Ce que Zyvro a fait", None)))
                    .when(history.is_empty(), |c| {
                        c.child(div().text_size(u(text::SM)).text_color(theme::text_tertiary()).child("Rien pour l’instant : ce que Zyvro décide seul (vérifications adoptées, pause d’un abonnement…) s’inscrit ici."))
                    })
                    .children(history.into_iter().map(|(at, source)| match source {
                        AnyElementSource::Notice(text) => {
                            event_line(event_icon(IconName::Info, theme::text_tertiary()), div().text_color(theme::text_secondary()).child(format!("{text} · {}", ui::ago(at, now))))
                                .into_any_element()
                        }
                        AnyElementSource::Decision(d) => resolved_line(&d, now),
                    })),
            )
            .into_any_element()
    }
}

/// Une entrée de l'historique de « Maintenant », avant d'être dessinée.
enum AnyElementSource {
    Notice(String),
    Decision(Box<Decision>),
}

/// Un bandeau et ses boutons : à droite, ou dessous quand le fil est étroit.
fn banner_with_actions(banner: Div, buttons: impl IntoIterator<Item = AnyElement>, stacked: bool) -> Div {
    let row = ui::actions(buttons);
    if stacked {
        // L'icône (16) et son écart : les boutons s'alignent sous le texte.
        banner.flex_wrap().child(div().w_full().pl(u(16. + sp::S5)).child(row))
    } else {
        banner.child(row)
    }
}

/// Ce qui t'attend dans ce fil, épinglé au-dessus du champ : combien, et « Voir ».
fn waiting_bar(waiting: &[(usize, String)], cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let (target, first) = waiting.first()?;
    let target = *target;
    let text = match waiting.len() {
        1 => first.clone(),
        n => format!("{n} décisions t’attendent dans ce fil"),
    };
    Some(
        div()
            .flex()
            .items_center()
            .gap(u(sp::S4))
            .h(u(size::CONTROL_LG))
            .pl(u(sp::S5))
            .pr(u(sp::S2))
            .rounded(u(radius::MD))
            .border_1()
            .border_color(Tone::Attention.border())
            .bg(Tone::Attention.subtle())
            .child(ui::dot(Some(Tone::Attention), true))
            .child(div().flex_none().text_size(u(text::SM)).font_weight(FontWeight::SEMIBOLD).text_color(Tone::Attention.text()).child("Ce qui t’attend"))
            .child(div().flex_1().min_w_0().truncate().text_size(u(text::SM)).text_color(theme::text_secondary()).child(text))
            .child(
                ui::button("waiting-show", "Voir", ButtonKind::Ghost, None, true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.thread_scroll.scroll_to_top_of_item(target);
                        cx.notify();
                    })),
            )
            .into_any_element(),
    )
}

/// Le bas d'un fil qui ne reçoit plus de message.
fn closed_note(text: &str) -> AnyElement {
    div()
        .flex_none()
        .border_t_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .w_full()
                .max_w(u(size::READING))
                .mx_auto()
                .px(u(GUTTER))
                .py(u(sp::S6))
                .text_size(u(text::SM))
                .text_color(theme::text_tertiary())
                .child(text.to_owned()),
        )
        .into_any_element()
}

/// Une livraison tranchée : compacte, mais lisible.
fn delivery_done(d: &Decision, stats: Stats, now: u64) -> AnyElement {
    let Some(r) = &d.resolution else { return div().into_any_element() };
    let expired = r.answer == tools::EXPIRED;
    let reverted = r.answer.starts_with("revert/");
    let (title, tone) = if expired {
        ("Livraison close sans réponse".to_owned(), None)
    } else if reverted {
        ("Fusions annulées".to_owned(), Some(Tone::Danger))
    } else if r.answer.starts_with("accept/") {
        ("Livraison validée".to_owned(), Some(Tone::Success))
    } else {
        (format!("Livraison : {}", r.label), Some(Tone::Success))
    };
    let mut meta = vec![format!("par {}, {}", resolver(&r.by), ui::ago(r.at, now))];
    if stats.total > 0 {
        meta.push(stats.merged_text());
    }
    if stats.tokens > 0 {
        meta.push(format!("{} jetons", zyvro_core::cost::format_tokens(stats.tokens)));
    }
    ui::card()
        .flex()
        .items_start()
        .gap(u(sp::S5))
        .px(u(sp::S6))
        .py(u(sp::S5))
        .child(ui::tile(if reverted { IconName::Undo } else { IconName::Check }, size::CONTROL_SM, 14., tone))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(sp::S1))
                .child(div().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(meta.join(" · ")))
                .when_some(r.note.clone().filter(|_| !expired || r.by != Actor::Human), |c, note| {
                    c.child(div().text_size(u(text::XS)).text_color(theme::text_secondary()).child(note))
                }),
        )
        .into_any_element()
}

/// Ce que fait l'agent en ce moment, sous la ligne qui dit qu'il travaille.
fn step_row(text: &str) -> AnyElement {
    div()
        .pl(u(EVENT_TEXT_INDENT))
        .truncate()
        .text_size(u(text::XS))
        .text_color(theme::text_secondary())
        .child(text.to_owned())
        .into_any_element()
}

/// Les demandes de permission traitées, repliées en une ligne.
fn noise_line(noise: &[&Decision], open: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let by_you = noise.iter().filter(|d| d.resolution.as_ref().is_some_and(|r| r.by == Actor::Human)).count();
    let n = noise.len();
    let who = if by_you == n {
        format!(", {} par toi", ui::plural_word(n, "traitée"))
    } else {
        format!(" ({by_you} par toi, les autres closes par Zyvro)")
    };
    div()
        .id(SharedString::from(format!("noise-{}", noise[0].id)))
        .cursor_pointer()
        .hover(|s| s.text_color(theme::text_secondary()))
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_noise = !this.show_noise;
            cx.notify();
        }))
        .child(event_line(
            event_icon(IconName::Lock, theme::text_tertiary()),
            div()
                .flex()
                .flex_wrap()
                .gap_x(u(sp::S3))
                .child(format!("{} de permission des sessions{who}", ui::plural(n, "demande")))
                .child(div().text_color(Tone::Accent.text()).child(if open { "Replier" } else { "Voir" })),
        ))
        .into_any_element()
}

fn task_row(row: &PlanRow, session: Option<&AgentInfo>, selected: bool, compact: bool, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let (task, flag) = (&row.task, row.flag);
    let tone = if row.dropped { None } else { flag.map(ui::flag_tone).or_else(|| ui::stage_tone(task.stage)) };
    let after = |ids: &[TaskId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let state = match (task.stage, flag) {
        (Stage::Merged, _) if row.dropped => "Fusion annulée".to_owned(),
        _ if row.dropped => "Abandonnée".to_owned(),
        (_, Some(Flag::Failed)) => "En échec".to_owned(),
        (_, Some(Flag::Waiting)) => "T’attend".to_owned(),
        (Stage::Draft, _) => format!("Proposée · {}", task.lane.format(task.budget)),
        (Stage::Ready, Some(Flag::Blocked)) => format!("Après {}", after(&task.depends_on)),
        (Stage::Ready, _) => match &row.waits_for {
            Some((other, _)) => format!("Après {other}, mêmes fichiers"),
            None if row.held => "Prête · en pause".to_owned(),
            None => "Prête".to_owned(),
        },
        (Stage::Running, _) => match session {
            Some(s) => format!("Session · {} · {} jetons", ui::elapsed(now.saturating_sub(s.started_at)), zyvro_core::cost::format_tokens(s.tokens)),
            None => "En cours".to_owned(),
        },
        (Stage::Verifying | Stage::Review, _) => match session {
            Some(s) if s.kind == AgentKind::Reviewer => "Relecture".to_owned(),
            _ => "Vérifications et relecture".to_owned(),
        },
        (Stage::Approved, _) => "Fusion en cours".to_owned(),
        (Stage::Merged, _) => "Fusionnée".to_owned(),
    };
    let report = (!compact).then(|| match (task.stage, &row.waits_for) {
        (Stage::Draft, _) => {
            let mut parts = Vec::new();
            if !task.depends_on.is_empty() {
                parts.push(format!("après {}", after(&task.depends_on)));
            }
            if !task.touches.is_empty() {
                parts.push(format!("touche {}", task.touches.join(", ")));
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
        (Stage::Ready, Some((other, path))) => Some(format!("{other} modifie aussi {path} : elle partira après sa fusion, pour éviter un conflit")),
        // Un agent y travaille : ce qu'il fait en ce moment, lu dans son flux.
        _ => match session.and_then(|s| s.step()) {
            Some(step) => Some(format!("{} · {}", step.text, ui::ago(step.at, now))),
            None => task.activity.clone().or_else(|| task.summary.clone()),
        },
    });
    let id = task.id;
    let running = tone == Some(Tone::Running) && session.is_some();
    let lead = if running { ui::running_dot(SharedString::from(format!("task-dot-{id}")), true).into_any_element() } else { ui::dot(tone, true).into_any_element() };
    div()
        .id(SharedString::from(format!("task-{id}")))
        .flex()
        .items_start()
        .gap(u(sp::S4))
        .px(u(sp::S4))
        .py(u(sp::S3))
        .rounded(u(radius::MD))
        .border_1()
        .cursor_pointer()
        // La sélection se lit comme dans l'avancement : fond et anneau.
        .when(selected, |r| r.bg(theme::bg_selected()).border_color(theme::focus_ring()))
        .when(!selected, |r| r.border_color(theme::transparent()).hover(|s| s.bg(theme::bg_hover())))
        .active(|s| s.bg(theme::bg_active()))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(div().flex().flex_none().items_center().h(u(text::CONTROL * leading::NORMAL)).child(lead))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(sp::S1))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .line_height(relative(leading::NORMAL))
                        .child(div().flex_1().min_w_0().truncate().text_size(u(text::CONTROL)).child(task.title.clone()))
                        .child(mono(id.to_string()).text_size(u(text::XXS)))
                        .child(div().flex_none().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(state)),
                )
                .when_some(report.flatten(), |c, report| c.child(div().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(report))),
        )
        .into_any_element()
}
