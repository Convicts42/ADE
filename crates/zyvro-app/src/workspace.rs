//! La fenêtre de Zyvro : état de la coque, exécution des actions, mise en page.
//!
//! L'interface n'est qu'une passerelle : elle lit l'état du moteur et agit par
//! les mêmes outils que les agents, en tant qu'humain.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, FocusHandle, KeyDownEvent, ModifiersChangedEvent, Subscription, Window, div,
    px, relative,
};
use serde_json::json;
use zyvro_core::command::{self, Command};
use zyvro_core::decision::DecisionKind;
use zyvro_core::ids::DecisionId;
use zyvro_core::model::{Activity, Human, Project, Usage};
use zyvro_core::tools;
use zyvro_core::{Action, Actor, Destination, ShellSnapshot, Zoom};
use zyvro_engine::{Engine, McpServer, Orchestrator, git_branch};

use crate::actions::{self as act, go};
use crate::intent::{IntentDialog, IntentEvent};
use crate::palette::{Palette, PaletteEvent};
use crate::review::Review;
use crate::theme::{self, FONT_SANS, REM_PX, u};

/// Message éphémère en bas à droite.
pub struct Toast {
    pub id: u64,
    pub title: String,
    pub text: String,
}

pub struct Workspace {
    pub(crate) focus: FocusHandle,
    pub(crate) route: Destination,
    pub(crate) engine: Arc<Engine>,
    pub(crate) mcp: McpServer,
    pub(crate) agents: Orchestrator,
    pub(crate) snapshot: ShellSnapshot,
    pub(crate) active_project: usize,
    pub(crate) dnd: bool,
    pub(crate) zoom: Zoom,
    pub(crate) menu_open: bool,
    pub(crate) toast: Option<Toast>,
    pub(crate) commands: Vec<Command>,
    palette: Option<(Entity<Palette>, Subscription)>,
    intent: Option<(Entity<IntentDialog>, Subscription)>,
    /// La revue d'une tâche, ouverte par-dessus l'écran Tâches.
    pub(crate) review: Option<Review>,
    /// Le formulaire des vérifications, tant que les Réglages sont ouverts.
    pub(crate) checks_form: Option<crate::checks_form::ChecksForm>,
    /// L'écran Savoir : recherche, ajout, correction, retrait.
    pub(crate) knowledge_view: Option<crate::knowledge_view::KnowledgeView>,
    toast_seq: u64,
    /// Alt pressé seul, sans autre touche : au relâchement, le menu s'ouvre.
    alt_armed: bool,
    me: Human,
}

impl Workspace {
    pub fn new(engine: Arc<Engine>, mcp: McpServer, agents: Orchestrator, cx: &mut Context<Self>) -> Self {
        // Chaque changement du moteur (y compris venu d'un agent par MCP)
        // redessine la fenêtre.
        let mut changes = engine.changes();
        cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |ws, cx| ws.refresh(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let me = Human::from_env();
        let mut ws = Self {
            focus: cx.focus_handle(),
            route: Destination::Gateway,
            snapshot: ShellSnapshot {
                projects: Vec::new(),
                branch: None,
                ahead: None,
                build: None,
                agents_active: 0,
                waiting: 0,
                online: true,
                usage: None,
                me: me.clone(),
            },
            engine,
            mcp,
            agents,
            active_project: 0,
            dnd: false,
            zoom: Zoom::default(),
            menu_open: false,
            toast: None,
            commands: command::registry(),
            palette: None,
            intent: None,
            review: None,
            checks_form: None,
            knowledge_view: None,
            toast_seq: 0,
            alt_armed: false,
            me,
        };
        ws.snapshot = ws.build_snapshot();
        ws
    }

    /// Ce que la coque affiche, tiré du moteur. Rien d'inventé : ce qui n'est
    /// pas mesuré (build, coûts) reste vide.
    fn build_snapshot(&self) -> ShellSnapshot {
        let now = zyvro_engine::engine::now_ms();
        let (waiting, running, usage) = self.engine.read(|s| {
            let running = s.tasks.values().any(|t| t.stage == zyvro_core::work::Stage::Running);
            // Rien de mesuré, rien d'affiché.
            let gauge = |p| s.costs.tightest(p, now).map(|l| (l.window_label().to_owned(), l.percent));
            let (claude, codex) = (gauge(zyvro_core::cost::Provider::Claude), gauge(zyvro_core::cost::Provider::Codex));
            let usage = (s.costs.total.runs > 0 || claude.is_some() || codex.is_some())
                .then(|| Usage { claude, codex, today_tokens: s.costs.since(now, 1).tokens.billable() });
            (s.waiting_count(), running, usage)
        });
        // Les agents qui tournent vraiment, pas ceux que les tâches mentionnent.
        let agents = self.agents.agents().len() as u32;
        let activity = if waiting > 0 {
            Activity::Waiting
        } else if running {
            Activity::Running
        } else {
            Activity::Idle
        };
        let name = self.engine.name();
        ShellSnapshot {
            projects: vec![Project { id: name.clone(), name, activity, waiting }],
            branch: git_branch(self.engine.root()),
            ahead: None,
            build: None,
            agents_active: agents,
            waiting,
            online: true,
            usage,
            me: self.me.clone(),
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.snapshot = self.build_snapshot();
        cx.notify();
    }

    /// Répond à une décision, en tant qu'humain.
    pub(crate) fn resolve(&mut self, decision: DecisionId, answer: &str, cx: &mut Context<Self>) {
        let result = self.engine.call(
            &Actor::Human,
            tools::DECISION_RESOLVE,
            json!({ "decision": decision, "answer": answer }),
        );
        match result {
            Ok(out) => {
                let label = out["label"].as_str().unwrap_or(answer).to_owned();
                let text = match out["knowledge"].as_str() {
                    Some(k) => format!("« {label} ». Ajoutée au savoir du projet ({k})."),
                    None => format!("« {label} »."),
                };
                self.notify(&format!("Réponse enregistrée pour {decision}"), &text, cx);
            }
            Err(e) => self.notify("Réponse refusée", &e.to_string(), cx),
        }
    }

    /// Exécute une action, d'où qu'elle vienne : clic, palette, raccourci.
    pub fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(action, Action::TogglePalette | Action::ToggleAppMenu | Action::Dismiss) {
            self.close_overlays(window, cx);
        }
        match action {
            Action::Navigate(dest) => {
                self.review = None;
                self.route = dest;
                // Relu depuis le moteur à chaque visite ; rien n'est gardé ailleurs.
                if dest == Destination::Settings {
                    self.open_checks_form(window, cx);
                } else {
                    self.checks_form = None;
                }
                if dest == Destination::Knowledge {
                    self.open_knowledge_view(window, cx);
                } else {
                    self.knowledge_view = None;
                }
            }
            Action::TogglePalette => {
                self.menu_open = false;
                self.close_intent(window, cx);
                if self.palette.is_some() {
                    self.close_palette(window, cx);
                } else {
                    self.open_palette(window, cx);
                }
            }
            Action::ToggleAppMenu => {
                self.close_palette(window, cx);
                self.close_intent(window, cx);
                self.menu_open = !self.menu_open;
            }
            Action::Dismiss => {
                if self.menu_open {
                    self.menu_open = false;
                } else if self.intent.is_some() {
                    self.close_intent(window, cx);
                } else if self.palette.is_some() {
                    self.close_palette(window, cx);
                } else {
                    self.close_review(window, cx);
                }
            }
            Action::NewIntent => self.open_intent(window, cx),
            Action::ToggleAgents => {
                let paused = !self.agents.paused();
                self.agents.set_paused(paused);
                if paused {
                    self.notify("Agents suspendus", "Plus aucun lancement. Ceux qui travaillent finissent leur tâche.", cx);
                } else {
                    self.notify("Agents repris", "Le manager et les sessions repartent sur le travail en attente.", cx);
                }
            }
            Action::OpenProject => self.notify(
                "Ouvrir un projet",
                "Pour l’instant, Zyvro ouvre le dossier où il est lancé (ou celui passé en argument).",
                cx,
            ),
            Action::ToggleDoNotDisturb => self.dnd = !self.dnd,
            Action::ZoomIn => self.set_zoom(self.zoom.zoom_in(), window),
            Action::ZoomOut => self.set_zoom(self.zoom.zoom_out(), window),
            Action::ZoomReset => self.set_zoom(Zoom::default(), window),
            Action::ToggleMaximize => window.zoom_window(),
            Action::Minimize => window.minimize_window(),
            Action::Quit => {
                self.agents.stop_all();
                cx.quit();
            }
        }
        cx.notify();
    }

    fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.close_palette(window, cx);
        self.close_intent(window, cx);
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commands = self.commands.clone();
        let palette = cx.new(|cx| Palette::new(commands, window, cx));
        let subscription = cx.subscribe_in(&palette, window, |this, _, event, window, cx| match event {
            PaletteEvent::Run(action) => this.run(*action, window, cx),
            PaletteEvent::Close => {
                this.close_palette(window, cx);
                cx.notify();
            }
        });
        palette.update(cx, |p, cx| p.focus(window, cx));
        self.palette = Some((palette, subscription));
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            window.focus(&self.focus, cx);
        }
    }

    fn open_intent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| IntentDialog::new(window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, _, event, window, cx| {
            match event {
                IntentEvent::Submit(text) => {
                    match this.engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": text })) {
                        Ok(out) => {
                            let id = out["intent"].as_str().unwrap_or("").to_owned();
                            this.close_intent(window, cx);
                            this.notify(
                                &format!("Intention {id} enregistrée"),
                                "Elle attend l’agent chef, qui la découpera en tâches. Tu la retrouves sur la Passerelle.",
                                cx,
                            );
                        }
                        Err(e) => this.notify("Intention refusée", &e.to_string(), cx),
                    }
                }
                IntentEvent::Close => this.close_intent(window, cx),
            }
            cx.notify();
        });
        dialog.update(cx, |d, cx| d.focus(window, cx));
        self.intent = Some((dialog, subscription));
    }

    fn close_intent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.intent.take().is_some() {
            window.focus(&self.focus, cx);
        }
    }

    fn set_zoom(&mut self, zoom: Zoom, window: &mut Window) {
        self.zoom = zoom;
        window.set_rem_size(px(REM_PX * zoom.factor() as f32));
    }

    pub fn notify(&mut self, title: &str, text: &str, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let id = self.toast_seq;
        self.toast = Some(Toast { id, title: title.into(), text: text.into() });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.id == id) {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn close_toast(&mut self, cx: &mut Context<Self>) {
        self.toast = None;
        cx.notify();
    }

    fn on_modifiers(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.modifiers;
        let alt_only = m.alt && !m.control && !m.shift && !m.platform;
        if alt_only {
            self.alt_armed = true;
        } else if self.alt_armed && !m.alt && !m.control && !m.shift && !m.platform {
            self.alt_armed = false;
            self.run(Action::ToggleAppMenu, window, cx);
        } else {
            self.alt_armed = false;
        }
    }

    /// Dans Needs you, les touches affichées répondent à la première décision.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.alt_armed = false;
        let m = event.keystroke.modifiers;
        if self.has_overlay() || m.control || m.alt || m.platform {
            return;
        }
        let key = event.keystroke.key.to_lowercase();
        if self.review.is_some() {
            if self.review_key(&key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.route != Destination::NeedsYou {
            return;
        }
        let hit = self.engine.read(|s| {
            let d = s.open_decisions().next()?;
            // « O » ouvre la revue d'une décision de revue ou de fusion.
            if key == "o" && matches!(d.kind, DecisionKind::Review | DecisionKind::Merge) {
                return d.task.map(|t| (d.id, "open".to_owned(), Some(t)));
            }
            let choice = d.choices.iter().find(|c| c.key.to_lowercase() == key).map(|c| c.key.clone());
            let action = d
                .actions
                .iter()
                .find(|a| a.key.as_deref().is_some_and(|k| k.to_lowercase() == key))
                .map(|a| a.id.clone());
            choice.or(action).map(|answer| (d.id, answer, d.task))
        });
        if let Some((id, answer, task)) = hit {
            cx.stop_propagation();
            match (answer.as_str(), task) {
                ("open", Some(task)) => self.go_review(task, window, cx),
                _ => self.answer(id, &answer, task, window, cx),
            }
        }
    }

    fn has_overlay(&self) -> bool {
        self.palette.is_some() || self.menu_open || self.intent.is_some()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Pendant qu'on écrit un retour, « g » puis « n » sont des lettres, pas
        // un raccourci : « ligne » ne doit pas ouvrir Needs you.
        let typing = self.review.as_ref().is_some_and(|r| r.writing())
            || self.checks_form.as_ref().is_some_and(|f| f.typing())
            || self.knowledge_view.as_ref().is_some_and(|v| v.typing());
        let key_context = if self.has_overlay() || typing { "Workspace overlay" } else { act::WORKSPACE };

        div()
            .id("workspace")
            .key_context(key_context)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &act::TogglePalette, w, cx| this.run(Action::TogglePalette, w, cx)))
            .on_action(cx.listener(|this, _: &act::ToggleAppMenu, w, cx| this.run(Action::ToggleAppMenu, w, cx)))
            .on_action(cx.listener(|this, _: &act::Dismiss, w, cx| this.run(Action::Dismiss, w, cx)))
            .on_action(cx.listener(|this, _: &act::NewIntent, w, cx| this.run(Action::NewIntent, w, cx)))
            .on_action(cx.listener(|this, _: &act::OpenProject, w, cx| this.run(Action::OpenProject, w, cx)))
            .on_action(cx.listener(|this, _: &act::ToggleDoNotDisturb, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomIn, w, cx| this.run(Action::ZoomIn, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomOut, w, cx| this.run(Action::ZoomOut, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomReset, w, cx| this.run(Action::ZoomReset, w, cx)))
            .on_action(cx.listener(|this, _: &act::GoGateway, w, cx| this.run(go(Destination::Gateway), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoNeedsYou, w, cx| this.run(go(Destination::NeedsYou), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoTasks, w, cx| this.run(go(Destination::Tasks), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoAgents, w, cx| this.run(go(Destination::Agents), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoCosts, w, cx| this.run(go(Destination::Costs), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoKnowledge, w, cx| this.run(go(Destination::Knowledge), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoSettings, w, cx| this.run(go(Destination::Settings), w, cx)))
            .on_modifiers_changed(cx.listener(Self::on_modifiers))
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .text_color(theme::text_primary())
            .font_family(FONT_SANS)
            .text_size(u(13.))
            .line_height(relative(1.45))
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_rail(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(
                                div()
                                    .id("main")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_y_scroll()
                                    .child(if self.review.is_some() {
                                        self.render_review(window, cx)
                                    } else {
                                        self.render_screen(cx)
                                    }),
                            )
                            .when_some(self.palette.as_ref(), |stage, (palette, _)| {
                                stage.child(scrim("palette-scrim", cx).child(palette.clone()))
                            })
                            .when_some(self.intent.as_ref(), |stage, (dialog, _)| {
                                stage.child(scrim("intent-scrim", cx).child(dialog.clone()))
                            })
                            .children(self.render_toast(cx)),
                    ),
            )
            .child(self.render_status_bar(cx))
            .when(self.menu_open, |root| root.child(self.render_app_menu(cx)))
    }
}

/// Le voile sous un calque : un clic dessus le ferme.
fn scrim(id: &'static str, cx: &mut Context<Workspace>) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .bg(theme::bg_overlay())
        .flex()
        .justify_center()
        .items_start()
        .pt(u(40.))
        .px(u(16.))
        .on_click(cx.listener(|this, _, w, cx| this.run(Action::Dismiss, w, cx)))
}

/// Un bouton fantôme carré, avec icône seule (24 px).
pub fn icon_button(id: &'static str) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(24.))
        .rounded(u(5.))
        .cursor_pointer()
        .group(crate::ui::HOVER)
        .hover(|s| s.bg(theme::bg_hover()))
}
