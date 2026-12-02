//! Le fil d'une intention : la conversation avec le manager, et ce qui s'y
//! rattache dans l'ordre du temps — plans et leurs tâches en direct, questions,
//! décisions, livraison. L'Atelier est le fil de ce qui ne relève d'aucune
//! intention : ce que Zyvro a fait seul, les agents au travail.

use std::collections::BTreeMap;

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FontWeight, SharedString, Subscription, Window, div, relative};
use serde_json::json;
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::tools;
use zyvro_core::work::{Flag, Intent, IntentStatus, Message, Stage, Task};
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::actions as act;
use crate::decisions::resolved_line;
use crate::screens::{empty_state, mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::{View, Workspace};

/// Le champ pour écrire au manager, attaché à un fil ou à une nouvelle intention.
pub(crate) struct Composer {
    pub(crate) view: View,
    input: Entity<TextareaState>,
    pub(crate) focused: bool,
    _subscription: Subscription,
}

/// Une tâche d'un plan, avec ce qui la retient.
struct PlanRow {
    task: Task,
    flag: Option<Flag>,
    /// La tâche en cours qui modifie les mêmes chemins, et lequel.
    waits_for: Option<(zyvro_core::ids::TaskId, String)>,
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

/// Le texte du manager, sans le gras du Markdown.
fn plain(text: &str) -> String {
    text.replace("**", "")
}

impl Workspace {
    /// Prépare le champ du fil affiché, s'il n'est pas déjà le bon.
    pub(crate) fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = matches!(self.view, View::Intent(_) | View::NewIntent);
        if !wanted {
            self.composer = None;
            return;
        }
        if self.composer.as_ref().is_some_and(|c| c.view == self.view) {
            return;
        }
        let placeholder = match self.view {
            View::NewIntent => "Ce que tu veux obtenir, en langage courant. Par exemple : « Charger les mips à la demande sans bloquer le rendu. »",
            _ => "Écris au manager : une précision, une question, un changement de plan…",
        };
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 10).placeholder(placeholder));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { secondary: true, .. } => this.send(window, cx),
                InputEvent::Focus => {
                    if let Some(c) = this.composer.as_mut() {
                        c.focused = true;
                    }
                }
                InputEvent::Blur => {
                    if let Some(c) = this.composer.as_mut() {
                        c.focused = false;
                    }
                }
                _ => {}
            }
            cx.notify();
        });
        self.composer = Some(Composer { view: self.view, input, focused: false, _subscription: subscription });
    }

    pub(crate) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &self.composer {
            c.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Envoie ce qui est écrit : un message dans le fil, ou une nouvelle intention.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = &self.composer else { return };
        let text = composer.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let input = composer.input.clone();
        match composer.view {
            View::Intent(id) => match self.engine.call(&Actor::Human, tools::INTENT_MESSAGE, json!({ "intent": id, "text": text })) {
                Ok(_) => {
                    input.update(cx, |i, cx| i.set_value("", window, cx));
                    self.thread_scroll.scroll_to_bottom();
                }
                Err(e) => self.notify("Message refusé", &e.to_string(), cx),
            },
            View::NewIntent => match self.engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": text })) {
                Ok(out) => {
                    if let Some(id) = out["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok()) {
                        self.select_intent(id, window, cx);
                    }
                }
                Err(e) => self.notify("Intention refusée", &e.to_string(), cx),
            },
            View::Screen(_) => {}
        }
        cx.notify();
    }

    fn revert_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        self.confirm_revert = None;
        self.agents.revert_intent(id);
        self.notify(&format!("Retour sur {id}"), "Zyvro annule ses fusions dans la branche principale ; le résultat arrive dans le fil.", cx);
    }

    fn drop_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" })) {
            Ok(_) => self.notify(&format!("{id} abandonnée"), "Ses tâches ne seront pas lancées. Le fil reste dans le journal.", cx),
            Err(e) => self.notify("Refusé", &e.to_string(), cx),
        }
    }

    /// `beside` : l'avancement est montré à côté ; le fil ne garde alors des
    /// plans qu'une ligne.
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
            let tokens = totals.tokens.billable();
            let titles: BTreeMap<_, _> = s.tasks.values().map(|t| (t.id, t.title.clone())).collect();
            let merged = intent.tasks.iter().filter(|t| s.tasks.get(t).is_none_or(|t| t.stage == Stage::Merged)).count();
            Some((intent, items, tokens, titles, merged))
        });
        let blocker = self.agents.start_blocker();
        let Some((intent, mut items, tokens, titles, merged)) = data else {
            return empty_state(IconName::Info, None, "Intention introuvable", "Elle n’est ni en mémoire ni dans le journal de ce projet.").into_any_element();
        };
        // Un nouvel élément dans le fil : on descend le voir.
        let seen = (self.view, items.len());
        if self.thread_seen != Some(seen) {
            self.thread_seen = Some(seen);
            self.thread_scroll.scroll_to_bottom();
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
        let first_open = items.iter().find_map(|i| match i {
            Item::Decision(d) if d.is_open() => Some(d.id),
            _ => None,
        });
        let manager = agents.iter().find(|a| a.kind == AgentKind::Manager && a.target == id.to_string()).cloned();
        let sessions: BTreeMap<String, AgentInfo> =
            agents.iter().filter(|a| a.kind != AgentKind::Manager).map(|a| (a.target.clone(), a.clone())).collect();

        let mut rows: Vec<AnyElement> = Vec::new();
        // Les permissions déjà traitées : une ligne qui les compte, dépliable.
        let mut noise: Vec<&Decision> = Vec::new();
        let show_noise = self.show_noise;
        let flush = |noise: &mut Vec<&Decision>, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>| {
            if noise.is_empty() {
                return;
            }
            if show_noise {
                rows.extend(noise.iter().map(|d| resolved_line(d, now)));
            }
            rows.push(noise_line(noise, show_noise, cx));
            noise.clear();
        };
        for item in &items {
            if let Item::Decision(d) = item
                && !d.is_open()
                && d.kind.is_permission()
            {
                noise.push(d);
                continue;
            }
            flush(&mut noise, &mut rows, cx);
            rows.push(match item {
                Item::Message(m) => self.message_row(m, now),
                Item::Decision(d) if d.is_open() && d.kind == DecisionKind::Plan => self.plan_bar(d, first_open == Some(d.id), cx),
                Item::Decision(d) if d.is_open() => {
                    let title = d.task.and_then(|t| titles.get(&t).cloned());
                    self.decision_card(d, title, first_open == Some(d.id), now, cx)
                }
                Item::Decision(d) => resolved_line(d, now),
                Item::Plan(_, tasks) if beside => plan_line(tasks),
                Item::Plan(_, tasks) => plan_card(tasks, &sessions, open_task, now, cx),
            });
        }
        flush(&mut noise, &mut rows, cx);
        if let Some(b) = blocker.as_ref().filter(|_| !stuck.is_empty()) {
            rows.push(self.held_bar(&stuck, b, cx));
        }
        if let Some(m) = &manager {
            rows.push(working_row(
                &format!("Le manager lit le fil et prépare sa réponse · {} · {} jetons", ui::ago(m.started_at, now).replace("il y a ", ""), zyvro_core::cost::format_tokens(m.tokens)),
            ));
            if let Some(step) = m.step() {
                rows.push(step_row(&step.text));
            }
        } else if intent.awaits_manager() {
            let why = if self.agents.paused() { "les agents sont suspendus" } else { "il répond dès qu’il est libre, ou quand Codex sort de sa pause" };
            rows.push(working_row(&format!("En attente du manager : {why}")));
        }
        let closed = intent.status.is_closed();
        let meta = if intent.tasks.is_empty() {
            String::new()
        } else {
            let mut meta = format!("{merged}/{} fusionnées", intent.tasks.len());
            if tokens > 0 {
                meta.push_str(&format!(" · {} jetons", zyvro_core::cost::format_tokens(tokens)));
            }
            meta
        };
        let status_tone = match intent.status {
            IntentStatus::Done => Some(Tone::Success),
            IntentStatus::Dropped => None,
            _ if manager.is_some() || !sessions.is_empty() => Some(Tone::Running),
            _ => None,
        };

        let header = div()
            .flex()
            .items_center()
            .gap(u(10.))
            .min_w_0()
            .child(div().flex_1().min_w_0().truncate().text_size(u(17.)).font_weight(FontWeight::SEMIBOLD).child(intent.title()))
            .child(ui::pill(intent.status.label(), status_tone, true))
            .when(!meta.is_empty(), |h| h.child(div().flex_none().text_size(u(11.)).text_color(theme::text_tertiary()).child(meta)))
            .when(archived, |h| h.child(ui::pill("archivée", None, true)))
            .when(merged > 0 && intent.status != IntentStatus::Dropped && !archived, |h| {
                h.child(
                    ui::button("intent-revert", "Revenir sur l’intention", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm_revert = Some(id);
                            cx.notify();
                        })),
                )
            })
            .when(!closed && merged == 0, |h| {
                h.child(
                    ui::button("intent-drop", "Abandonner", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.drop_intent(id, cx))),
                )
            });
        let confirm = (self.confirm_revert == Some(id)).then(|| {
            div()
                .mt(u(10.))
                .flex()
                .items_center()
                .gap(u(10.))
                .px(u(14.))
                .py(u(10.))
                .rounded(u(8.))
                .border_1()
                .border_color(Tone::Danger.solid())
                .bg(Tone::Danger.subtle())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(u(12.))
                        .line_height(relative(1.5))
                        .child(format!(
                            "Annuler dans la branche principale les fusions de {merged} tâche{} de cette intention, en un commit ? Ses agents s’arrêtent, elle est abandonnée ; son travail reste dans l’historique Git.",
                            if merged > 1 { "s" } else { "" }
                        )),
                )
                .child(
                    ui::button("intent-revert-yes", "Revenir sur l’intention", ButtonKind::Danger, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.revert_intent(id, cx))),
                )
                .child(
                    ui::button("intent-revert-no", "Garder", ButtonKind::Ghost, None, true).on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_revert = None;
                        cx.notify();
                    })),
                )
        });

        let composer = if archived {
            div()
                .px(u(32.))
                .py(u(14.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .text_size(u(12.))
                .text_color(theme::text_tertiary())
                .child("Archivée : ce fil est relu depuis le journal, en lecture seule. Pour y donner une suite, décris-la dans une nouvelle intention.")
                .into_any_element()
        } else if intent.status == IntentStatus::Dropped {
            div()
                .px(u(32.))
                .py(u(14.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .text_size(u(12.))
                .text_color(theme::text_tertiary())
                .child("Intention abandonnée : son fil reste lisible, ses tâches ne seront pas lancées.")
                .into_any_element()
        } else {
            let hint = if intent.status == IntentStatus::Done {
                "Ctrl ⏎ pour envoyer · une suite rouvre la discussion avec le manager"
            } else {
                "Ctrl ⏎ pour envoyer · le manager lit le fil et peut ajuster le plan"
            };
            self.composer_box(hint, "Envoyer", cx)
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_none().border_b_1().border_color(theme::border_subtle()).child(
                    div().w_full().max_w(u(860.)).mx_auto().px(u(32.)).py(u(12.)).child(header).children(confirm),
                ),
            )
            .child(
                div()
                    .id("thread")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.thread_scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(u(16.))
                            .w_full()
                            .max_w(u(860.))
                            .mx_auto()
                            .px(u(32.))
                            .py(u(24.))
                            .children(rows),
                    ),
            )
            .child(composer)
            .into_any_element()
    }

    pub(crate) fn render_new_intent(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .gap(u(10.))
                    .w_full()
                    .max_w(u(860.))
                    .mx_auto()
                    .px(u(32.))
                    .pb(u(16.))
                    .child(ui::tile(IconName::Sparkle, 36., 20., Some(Tone::Accent)))
                    .child(div().text_size(u(18.)).font_weight(FontWeight::SEMIBOLD).child("Nouvelle intention"))
                    .child(
                        div()
                            .max_w(u(640.))
                            .text_size(u(12.5))
                            .line_height(relative(1.55))
                            .text_color(theme::text_secondary())
                            .child("Dis ce que tu veux obtenir, en langage courant. Le manager te répond dans le fil de l’intention : il te pose ses questions s’il lui manque un choix, puis te propose un plan que tu lances. Les tâches vérifiées et relues fusionnent seules ; tu valides le résultat à la fin."),
                    ),
            )
            .child(self.composer_box("Ctrl ⏎ pour envoyer au manager", "Envoyer au manager", cx))
            .into_any_element()
    }

    fn composer_box(&self, hint: &str, send: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(composer) = &self.composer else { return div().into_any_element() };
        let empty = composer.input.read(cx).value().trim().is_empty();
        div()
            .flex_none()
            .border_t_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_panel())
            .child(
                div()
                    .id("composer")
                    .key_context("Composer")
                    .on_action(cx.listener(|this, _: &act::Close, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .w_full()
                    .max_w(u(860.))
                    .mx_auto()
                    .px(u(32.))
                    .py(u(12.))
                    .child(
                        div()
                            .px(u(12.))
                            .py(u(10.))
                            .rounded(u(8.))
                            .bg(gpui_kit::rgb(0x0A0B0F))
                            .border_1()
                            .border_color(if composer.focused { theme::focus_ring() } else { theme::border_default() })
                            .text_size(u(13.))
                            .line_height(relative(1.5))
                            .child(Textarea::new(&composer.input)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .child(div().flex_1().text_size(u(11.)).text_color(theme::text_tertiary()).child(hint.to_owned()))
                            .child(
                                ui::button("composer-send", send.to_owned(), ButtonKind::Primary, Some("Ctrl ⏎"), true)
                                    .when(empty, |b| b.opacity(0.45))
                                    .on_click(cx.listener(|this, _, w, cx| this.send(w, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn message_row(&self, m: &Message, now: u64) -> AnyElement {
        let (who, mark) = match m.from {
            Actor::Human => ("Toi", ui::avatar(&self.snapshot.me.initials, 24.).into_any_element()),
            Actor::Manager => ("Manager", ui::tile(IconName::Sparkle, 24., 14., Some(Tone::Accent)).into_any_element()),
            _ => ("Zyvro", ui::tile(IconName::Cube, 24., 14., None).into_any_element()),
        };
        div()
            .flex()
            .gap(u(10.))
            .child(div().flex_none().child(mark))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(u(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(8.))
                            .child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(who))
                            .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(ui::ago(m.at, now))),
                    )
                    .child(div().text_size(u(13.)).line_height(relative(1.6)).child(plain(&m.text))),
            )
            .into_any_element()
    }

    /// Des tâches prêtes qui ne démarrent pas : pourquoi, et quoi faire.
    fn held_bar(&self, stuck: &[String], blocker: &zyvro_engine::StartBlocker, cx: &mut Context<Self>) -> AnyElement {
        let who = match stuck {
            [one] => format!("{one} est prête mais ne démarre pas"),
            many => format!("{} sont prêtes mais ne démarrent pas", many.join(", ")),
        };
        div()
            .flex()
            .items_center()
            .gap(u(10.))
            .px(u(14.))
            .py(u(10.))
            .rounded(u(8.))
            .border_1()
            .border_color(Tone::Attention.solid())
            .bg(Tone::Attention.subtle())
            .child(ui::icon(IconName::Pause, 16., Tone::Attention.text()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(who))
                    .child(div().text_size(u(11.5)).line_height(relative(1.5)).text_color(theme::text_secondary()).child(blocker.long.clone())),
            )
            .when(blocker.below_limit, |bar| {
                bar.child(
                    ui::button("held-continue", "Continuer jusqu’à la limite", ButtonKind::Primary, None, true).on_click(cx.listener(|this, _, _, cx| {
                        match this.engine.call(&Actor::Human, tools::POLICY_SET, json!({ "pause_at": 100 })) {
                            Ok(_) => this.notify("Sessions relancées", "Le seuil de pause est à la limite : les tâches prêtes partent. Tu peux le redescendre dans les Réglages.", cx),
                            Err(e) => this.notify("Refusé", &e.to_string(), cx),
                        }
                    })),
                )
            })
            .child(
                ui::button("held-settings", "Réglages", ButtonKind::Ghost, None, true)
                    .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::Navigate(zyvro_core::Destination::Settings), w, cx))),
            )
            .into_any_element()
    }

    /// Le plan à lancer, sous ses tâches : lancer, ou écrire au manager pour l'ajuster.
    fn plan_bar(&self, d: &Decision, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id;
        let budget = d.facts.iter().find(|f| f.label == "Budget").map(|f| f.text.clone()).unwrap_or_default();
        div()
            .flex()
            .items_center()
            .gap(u(10.))
            .px(u(14.))
            .py(u(10.))
            .rounded(u(8.))
            .border_1()
            .border_color(if focused { theme::focus_ring() } else { Tone::Attention.solid() })
            .bg(Tone::Attention.subtle())
            .child(ui::icon(IconName::Play, 16., Tone::Attention.text()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(d.title.clone()))
                    .child(
                        div()
                            .text_size(u(11.5))
                            .text_color(theme::text_secondary())
                            .child(format!("Budget {budget}. Lance-le, ou écris au manager pour l’ajuster.")),
                    ),
            )
            .children(d.actions.iter().map(|a| {
                let answer = a.id.clone();
                ui::button(SharedString::from(format!("{id}-{}", a.id)), a.label.clone(), ButtonKind::from(a.variant), a.key.as_deref(), true)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
            }))
            .into_any_element()
    }

    pub(crate) fn render_atelier(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let agents = self.agents.agents();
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
        let working: Vec<AnyElement> = agents
            .iter()
            .map(|a| {
                let kind = match a.kind {
                    AgentKind::Manager => "Manager",
                    AgentKind::Session => "Session",
                    AgentKind::Reviewer => "Relecteur",
                };
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .px(u(14.))
                    .py(u(8.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(ui::dot(Some(Tone::Running), true))
                    .child(div().w(u(80.)).flex_none().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(kind))
                    .child(mono(a.target.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(u(12.)).text_color(theme::text_secondary()).child(a.title.clone()))
                            .when_some(a.step(), |c, step| {
                                c.child(div().truncate().text_size(u(11.)).text_color(theme::text_tertiary()).child(step.text.clone()))
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(u(11.))
                            .text_color(theme::text_tertiary())
                            .child(format!("{} · {} jetons", ui::ago(a.started_at, now).replace("il y a ", "depuis "), zyvro_core::cost::format_tokens(a.tokens))),
                    )
                    .into_any_element()
            })
            .collect();
        let no_agents = working.is_empty();
        let paused = self.agents.paused();
        let branch = self.snapshot.branch.clone().unwrap_or_else(|| "Ta branche".to_owned());
        let (follow_text, follow_tone, follow_button) = match self.agents.main_follow() {
            None | Some(git::Follow::UpToDate) | Some(git::Follow::Advanced(_)) => {
                (format!("{branch} a tout le travail de Zyvro."), Some(Tone::Success), false)
            }
            Some(git::Follow::Dirty(n)) => (
                format!(
                    "{n} commit{s} de Zyvro attendent : ton dossier a des modifications non commitées. {branch} suivra dès qu’il sera propre.",
                    s = if n > 1 { "s" } else { "" }
                ),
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
            .gap(u(10.))
            .px(u(14.))
            .py(u(10.))
            .child(ui::dot(follow_tone, true))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(u(12.))
                    .line_height(relative(1.5))
                    .child(follow_text)
                    .child(
                        div()
                            .text_size(u(11.))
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
            .gap(u(24.))
            .child(div().flex().flex_col().gap(u(10.)).child(section_title("Ta branche", None)).child(follow_card))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(10.))
                    .child(section_title("Au travail", (!no_agents).then_some(agents.len())))
                    .child(ui::card().overflow_hidden().children(working).when(no_agents, |c| {
                        c.child(
                            div()
                                .px(u(14.))
                                .py(u(12.))
                                .text_size(u(12.))
                                .text_color(theme::text_tertiary())
                                .child(if paused { "Les agents sont suspendus (palette : « Suspendre ou reprendre les agents »)." } else { "Aucun agent ne travaille en ce moment." }),
                        )
                    })),
            )
            .when(!open.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(12.))
                        .child(section_title("Ce qui t’attend ici", Some(open.len())))
                        .children(open.iter().map(|d| self.decision_card(d, None, first == Some(d.id), now, cx))),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(section_title("Ce que Zyvro a fait", None))
                    .when(history.is_empty(), |c| {
                        c.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child("Rien pour l’instant : ce que Zyvro décide seul (vérifications adoptées, pause d’un abonnement…) s’inscrit ici."))
                    })
                    .children(history.into_iter().map(|(at, source)| match source {
                        AnyElementSource::Notice(text) => div()
                            .flex()
                            .items_start()
                            .gap(u(8.))
                            .py(u(2.))
                            .child(div().pt(u(1.)).child(ui::icon(IconName::Info, 14., theme::text_tertiary())))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(u(12.))
                                    .line_height(relative(1.5))
                                    .text_color(theme::text_secondary())
                                    .child(format!("{text} · {}", ui::ago(at, now))),
                            )
                            .into_any_element(),
                        AnyElementSource::Decision(d) => resolved_line(&d, now),
                    })),
            )
            .into_any_element()
    }
}

/// Une entrée de l'historique de l'Atelier, avant d'être dessinée.
enum AnyElementSource {
    Notice(String),
    Decision(Box<Decision>),
}

/// Ce que fait l'agent en ce moment, sous la ligne qui dit qu'il travaille.
fn step_row(text: &str) -> AnyElement {
    div()
        .pl(u(50.))
        .truncate()
        .text_size(u(11.5))
        .text_color(theme::text_secondary())
        .child(text.to_owned())
        .into_any_element()
}

/// Les demandes de permission traitées, repliées en une ligne.
fn noise_line(noise: &[&Decision], open: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let by_you = noise.iter().filter(|d| d.resolution.as_ref().is_some_and(|r| r.by == Actor::Human)).count();
    let n = noise.len();
    let text = format!(
        "{n} demande{s} de permission des sessions{}",
        if by_you == n { format!(", traitée{s} par toi", s = if n > 1 { "s" } else { "" }) } else { format!(" ({by_you} par toi, les autres closes par Zyvro)") },
        s = if n > 1 { "s" } else { "" }
    );
    div()
        .id(SharedString::from(format!("noise-{}", noise[0].id)))
        .flex()
        .items_center()
        .gap(u(8.))
        .pl(u(34.))
        .text_size(u(11.5))
        .text_color(theme::text_tertiary())
        .cursor_pointer()
        .hover(|s| s.text_color(theme::text_secondary()))
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_noise = !this.show_noise;
            cx.notify();
        }))
        .child(div().w(u(14.)).h(u(1.)).bg(theme::border_default()))
        .child(text)
        .child(div().text_color(Tone::Accent.text()).child(if open { "replier" } else { "voir" }))
        .into_any_element()
}

/// Un plan quand son avancement est montré à côté : une ligne.
fn plan_line(tasks: &[PlanRow]) -> AnyElement {
    let proposed = tasks.iter().all(|row| row.task.stage == Stage::Draft);
    let n = tasks.len();
    let merged = tasks.iter().filter(|r| r.task.stage == Stage::Merged).count();
    let ids: Vec<String> = tasks.iter().map(|r| r.task.id.to_string()).collect();
    let text = if proposed {
        format!("Plan proposé · {n} tâche{} ({}) · détail à droite", if n > 1 { "s" } else { "" }, ids.join(", "))
    } else {
        format!("Plan · {n} tâche{} ({}) · {merged} fusionnée{} · avancement à droite", if n > 1 { "s" } else { "" }, ids.join(", "), if merged > 1 { "s" } else { "" })
    };
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .pl(u(34.))
        .text_size(u(12.))
        .text_color(theme::text_secondary())
        .child(ui::dot(if merged == n { Some(Tone::Success) } else if proposed { None } else { Some(Tone::Running) }, true))
        .child(text)
        .into_any_element()
}

fn working_row(text: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .pl(u(34.))
        .text_size(u(12.))
        .text_color(theme::text_tertiary())
        .child(ui::dot(Some(Tone::Running), true))
        .child(text.to_owned())
        .into_any_element()
}

/// Les tâches d'un plan, en direct ; un clic ouvre la revue de la tâche à
/// côté du fil (`open` : celle qui l'est déjà).
fn plan_card(tasks: &[PlanRow], sessions: &BTreeMap<String, AgentInfo>, open: Option<TaskId>, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let proposed = tasks.iter().all(|row| row.task.stage == Stage::Draft);
    let title = if proposed {
        format!("Plan proposé · {} tâche{}", tasks.len(), if tasks.len() > 1 { "s" } else { "" })
    } else {
        format!("Plan · {} tâche{}", tasks.len(), if tasks.len() > 1 { "s" } else { "" })
    };
    div()
        .ml(u(34.))
        .flex()
        .flex_col()
        .gap(u(6.))
        .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(title))
        .child(ui::card().overflow_hidden().children(tasks.iter().map(|row| task_row(row, sessions.get(&row.task.id.to_string()), open == Some(row.task.id), now, cx))))
        .into_any_element()
}

fn task_row(row: &PlanRow, session: Option<&AgentInfo>, selected: bool, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let (task, flag) = (&row.task, row.flag);
    let tone = if row.dropped { None } else { flag.map(ui::flag_tone).or_else(|| ui::stage_tone(task.stage)) };
    let state = match (task.stage, flag) {
        (Stage::Merged, _) if row.dropped => "fusion annulée".to_owned(),
        _ if row.dropped => "abandonnée".to_owned(),
        (_, Some(Flag::Failed)) => "en échec".to_owned(),
        (_, Some(Flag::Waiting)) => "t’attend".to_owned(),
        (Stage::Draft, _) => format!("proposée · {}", task.lane.format(task.budget)),
        (Stage::Ready, Some(Flag::Blocked)) => {
            format!("après {}", task.depends_on.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))
        }
        (Stage::Ready, _) => match &row.waits_for {
            Some((other, _)) => format!("après {other}, mêmes fichiers"),
            None if row.held => "prête · en pause".to_owned(),
            None => "prête".to_owned(),
        },
        (Stage::Running, _) => match session {
            Some(s) => format!("session · {} · {} jetons", ui::ago(s.started_at, now).replace("il y a ", ""), zyvro_core::cost::format_tokens(s.tokens)),
            None => "en cours".to_owned(),
        },
        (Stage::Verifying | Stage::Review, _) => match session {
            Some(s) if s.kind == AgentKind::Reviewer => "relecture par Codex".to_owned(),
            _ => "vérification et relecture".to_owned(),
        },
        (Stage::Approved, _) => "fusion en cours".to_owned(),
        (Stage::Merged, _) => "fusionnée".to_owned(),
    };
    let touches = (!task.touches.is_empty()).then(|| format!("touche {}", task.touches.join(", ")));
    let report = match (task.stage, &row.waits_for) {
        (Stage::Draft, _) => touches,
        (Stage::Ready, Some((other, path))) => Some(format!("{other} modifie aussi {path} : elle partira après sa fusion, pour éviter un conflit")),
        // Un agent y travaille : ce qu'il fait en ce moment, lu dans son flux.
        _ => match session.and_then(|s| s.step()) {
            Some(step) => Some(format!("{} · {}", step.text, ui::ago(step.at, now))),
            None => task.activity.clone().or_else(|| task.summary.clone()).or(touches),
        },
    };
    let id = task.id;
    div()
        .id(SharedString::from(format!("task-{id}")))
        .flex()
        .items_start()
        .gap(u(10.))
        .px(u(14.))
        .py(u(8.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .cursor_pointer()
        .when(selected, |r| r.bg(theme::bg_selected()))
        .when(!selected, |r| r.hover(|s| s.bg(theme::bg_hover())))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(div().pt(u(5.)).child(ui::dot(tone, true)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .child(mono(id.to_string()))
                        .child(div().flex_1().min_w_0().truncate().text_size(u(12.5)).child(task.title.clone()))
                        .child(div().flex_none().text_size(u(11.)).text_color(theme::text_tertiary()).child(state)),
                )
                .when_some(report, |c, report| {
                    c.child(div().truncate().text_size(u(11.)).text_color(theme::text_tertiary()).child(report))
                }),
        )
        .into_any_element()
}
