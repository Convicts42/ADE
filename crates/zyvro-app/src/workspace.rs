//! La fenêtre de Zyvro : état de la coque, exécution des actions, mise en page.
//!
//! L'interface n'est qu'une passerelle : elle lit l'état du moteur et agit par
//! les mêmes outils que les agents, en tant qu'humain.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, FocusHandle, KeyDownEvent, ModifiersChangedEvent, ScrollHandle, Subscription, Window, div,
    px, relative,
};
use serde_json::json;
use zyvro_core::command::{self, Command};
use zyvro_core::decision::DecisionKind;
use zyvro_core::ids::{DecisionId, IntentId};
use zyvro_core::model::{Activity, Human, Project, Usage};
use zyvro_core::tools;
use zyvro_core::{Action, Actor, Destination, ShellSnapshot, Zoom};
use zyvro_engine::{Engine, McpServer, Orchestrator, git_branch};

use crate::actions::{self as act, go};
use crate::palette::{Palette, PaletteEvent};
use crate::review::Review;
use crate::thread::Composer;
use crate::theme::{self, FONT_SANS, REM_PX, u};

/// Message éphémère en bas à droite.
pub struct Toast {
    pub id: u64,
    pub title: String,
    pub text: String,
}

/// Ce qui a déjà été signalé à l'humain.
#[derive(Default)]
struct Attention {
    decisions: HashSet<DecisionId>,
    /// Réponses du manager déjà vues, par intention.
    replies: HashMap<IntentId, usize>,
}

/// Ce qui vient d'arriver pour l'humain.
enum Signal {
    Decision(DecisionId),
    Reply(IntentId),
}

/// Ce que montre la zone principale : le fil d'une intention, une nouvelle
/// intention à écrire, ou un espace (Atelier, Projet, Coûts, Réglages).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Intent(IntentId),
    NewIntent,
    Screen(Destination),
}

pub struct Workspace {
    pub(crate) focus: FocusHandle,
    pub(crate) view: View,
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
    /// Le champ pour écrire au manager, dans le fil ou pour une nouvelle intention.
    pub(crate) composer: Option<Composer>,
    pub(crate) thread_scroll: ScrollHandle,
    /// Le fil affiché et son nombre d'éléments : un de plus, on descend le voir.
    pub(crate) thread_seen: Option<(View, usize)>,
    /// Les demandes de permission traitées sont dépliées dans le fil.
    pub(crate) show_noise: bool,
    /// La revue d'une tâche, ouverte par-dessus le fil.
    pub(crate) review: Option<Review>,
    /// Le formulaire des vérifications, tant que les Réglages sont ouverts.
    pub(crate) checks_form: Option<crate::checks_form::ChecksForm>,
    /// L'écran Savoir : recherche, ajout, correction, retrait.
    pub(crate) knowledge_view: Option<crate::knowledge_view::KnowledgeView>,
    toast_seq: u64,
    /// La fenêtre a le clavier : pas de notification Windows pour ce qu'on voit déjà.
    window_active: bool,
    /// Ce qui a déjà été signalé (décisions, réponses du manager), par projet ;
    /// absent avant son premier relevé.
    attention: HashMap<PathBuf, Attention>,
    /// Où mène un clic sur la dernière notification : un projet, une vue.
    last_notified: Option<(PathBuf, View)>,
    /// Les projets ouverts, un onglet chacun, dans l'ordre ; celui de
    /// `active_project` a ses parties dans `engine`, `mcp` et `agents`.
    pub(crate) slots: Vec<crate::projects::Slot>,
    /// Le retour sur cette intention attend ta confirmation.
    pub(crate) confirm_revert: Option<IntentId>,
    /// Une intention qui a quitté la mémoire, relue depuis le journal pour
    /// être lue (en lecture seule) ; `None` pendant la lecture.
    pub(crate) archived: Option<(IntentId, Option<Arc<zyvro_core::ProjectState>>)>,
    /// Alt pressé seul, sans autre touche : au relâchement, le menu s'ouvre.
    alt_armed: bool,
    /// Zyvro vient de se ramener au premier plan : Windows simule pour cela
    /// un Alt, qui ne doit pas ouvrir le menu.
    raised_at: Option<std::time::Instant>,
    me: Human,
}

impl Workspace {
    /// `slots` : les projets ouverts, chacun avec ses parties ; `active` : celui qu'on montre.
    pub fn new(mut slots: Vec<crate::projects::Slot>, active: usize, cx: &mut Context<Self>) -> Self {
        // Chaque changement d'un moteur (y compris venu d'un agent par MCP)
        // redessine la fenêtre : badges des onglets, notifications.
        for slot in &slots {
            if let Some(opened) = &slot.held {
                Self::listen(&opened.engine, cx);
            }
        }
        let crate::projects::Opened { engine, mcp, agents, .. } = slots[active].held.take().expect("le projet montré est ouvert");

        let me = Human::from_env();
        let mut ws = Self {
            focus: cx.focus_handle(),
            view: View::NewIntent,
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
            active_project: active,
            slots,
            dnd: false,
            zoom: Zoom::default(),
            menu_open: false,
            toast: None,
            commands: command::registry(),
            palette: None,
            composer: None,
            thread_scroll: ScrollHandle::new(),
            thread_seen: None,
            show_noise: false,
            review: None,
            checks_form: None,
            knowledge_view: None,
            toast_seq: 0,
            window_active: true,
            attention: HashMap::new(),
            last_notified: None,
            confirm_revert: None,
            archived: None,
            alt_armed: false,
            raised_at: None,
            me,
        };
        ws.snapshot = ws.build_snapshot();
        ws.view = ws.default_view();
        ws
    }

    /// À l'ouverture : ce qui t'attend, sinon ce qui avance, sinon une nouvelle intention.
    fn default_view(&self) -> View {
        self.engine.read(|s| {
            let (waiting, active, _) = crate::sidebar::sidebar_rows(s, None, None);
            waiting.first().or(active.first()).map_or(View::NewIntent, |r| View::Intent(r.id))
        })
    }

    /// Lit l'état : celui de l'intention archivée affichée, sinon celui du moteur.
    pub(crate) fn read<R>(&self, f: impl FnOnce(&zyvro_core::ProjectState) -> R) -> R {
        match (&self.archived, self.view) {
            (Some((id, Some(state))), View::Intent(shown)) if *id == shown => f(state),
            _ => self.engine.read(f),
        }
    }

    /// L'intention affichée n'est plus en mémoire : son fil se relit depuis le
    /// journal, hors du thread de l'interface.
    fn load_archived(&mut self, id: IntentId, cx: &mut Context<Self>) {
        if self.engine.read(|s| s.intents.contains_key(&id)) || self.archived.as_ref().is_some_and(|(a, _)| *a == id) {
            return;
        }
        self.archived = Some((id, None));
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let state = cx.background_executor().spawn(async move { engine.read_archived_intent(id) }).await;
            this.update(cx, |ws, cx| {
                if ws.archived.as_ref().is_some_and(|(a, _)| *a == id) {
                    match state {
                        Ok(Some(state)) => ws.archived = Some((id, Some(Arc::new(state)))),
                        Ok(None) => ws.archived = None,
                        Err(e) => {
                            ws.archived = None;
                            ws.notify("Journal illisible", &e.to_string(), cx);
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Change ce que montre la zone principale.
    pub(crate) fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.review = None;
        self.view = view;
        match view {
            View::Intent(id) => self.load_archived(id, cx),
            _ => self.archived = None,
        }
        // Relu depuis le moteur à chaque visite ; rien n'est gardé ailleurs.
        if view == View::Screen(Destination::Settings) {
            self.open_checks_form(window, cx);
        } else {
            self.checks_form = None;
        }
        if view == View::Screen(Destination::Knowledge) {
            self.open_knowledge_view(window, cx);
        } else {
            self.knowledge_view = None;
        }
        self.ensure_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn select_intent(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlays(window, cx);
        self.set_view(View::Intent(id), window, cx);
    }

    /// Va à ce qui t'attend : le premier fil qui a une décision ouverte, sinon l'Atelier.
    pub(crate) fn open_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.engine.read(|s| crate::sidebar::sidebar_rows(s, None, None).0.first().map(|r| r.id));
        match first {
            Some(id) => self.select_intent(id, window, cx),
            None => self.run(Action::Navigate(Destination::Atelier), window, cx),
        }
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
        // Un onglet par projet ouvert, avec ce qui l'attend ; les autres continuent.
        let projects = self
            .slots
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                if i == self.active_project {
                    return Project { id: slot.root.display().to_string(), name: slot.name.clone(), activity, waiting };
                }
                let Some(opened) = slot.held.as_ref() else {
                    return Project { id: slot.root.display().to_string(), name: slot.name.clone(), activity: Activity::Idle, waiting: 0 };
                };
                let (waiting, running) = opened.engine.read(|s| (s.waiting_count(), s.tasks.values().any(|t| t.stage == zyvro_core::work::Stage::Running)));
                let activity = if waiting > 0 {
                    Activity::Waiting
                } else if running || !opened.agents.agents().is_empty() {
                    Activity::Running
                } else {
                    Activity::Idle
                };
                Project { id: slot.root.display().to_string(), name: slot.name.clone(), activity, waiting }
            })
            .collect();
        ShellSnapshot {
            projects,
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
        self.watch_attention(cx);
        cx.notify();
    }

    /// Les moteurs ouverts, celui à l'écran d'abord, avec leur dossier.
    fn engines(&self) -> Vec<(PathBuf, Arc<Engine>)> {
        let mut all = vec![(self.engine.root().to_path_buf(), self.engine.clone())];
        all.extend(self.slots.iter().filter_map(|s| s.held.as_ref().map(|o| (s.root.clone(), o.engine.clone()))));
        all
    }

    /// Relève, dans chaque projet ouvert, ce qui vient d'arriver pour l'humain
    /// — une décision ouverte, une réponse du manager — et le signale par une
    /// notification Windows quand ce n'est pas sous ses yeux (fenêtre cachée,
    /// ou un autre projet à l'écran). Une décision que Zyvro tranche seul dans
    /// la foulée n'est pas signalée. « Ne pas déranger » les tait toutes.
    fn watch_attention(&mut self, cx: &mut Context<Self>) {
        let shown = self.engine.root().to_path_buf();
        let mut waiting_total = 0usize;
        let mut waiting_where: Vec<String> = Vec::new();
        let mut fresh: Vec<(PathBuf, Signal)> = Vec::new();
        for (root, engine) in self.engines() {
            let (open, replies) = engine.read(|s| {
                let open: Vec<DecisionId> = s.open_decisions().map(|d| d.id).collect();
                let replies: Vec<(IntentId, usize)> =
                    s.intents.values().map(|i| (i.id, i.messages.iter().filter(|m| m.from == Actor::Manager).count())).collect();
                (open, replies)
            });
            if !open.is_empty() {
                waiting_total += open.len();
                waiting_where.push(engine.name());
            }
            let first = !self.attention.contains_key(&root);
            let seen = self.attention.entry(root.clone()).or_default();
            for id in open {
                if seen.decisions.insert(id) && !first {
                    fresh.push((root.clone(), Signal::Decision(id)));
                }
            }
            for (intent, count) in replies {
                let before = seen.replies.insert(intent, count).unwrap_or(0);
                if count > before && !first {
                    fresh.push((root.clone(), Signal::Reply(intent)));
                }
            }
        }
        let agents = self.snapshot.agents_active;
        let place = if self.slots.len() > 1 { waiting_where.join(", ") } else { self.engine.name() };
        let tooltip = match (waiting_total, agents) {
            (0, 0) => format!("Zyvro · {}", self.engine.name()),
            (0, n) => format!("Zyvro · {} · {n} agent{} au travail", self.engine.name(), if n > 1 { "s" } else { "" }),
            (1, _) => format!("Zyvro · {place} · une décision t’attend"),
            (n, _) => format!("Zyvro · {place} · {n} décisions t’attendent"),
        };
        crate::tray::set_status(&tooltip, waiting_total > 0);
        // Ce qui arrive dans le projet à l'écran, fenêtre visible, se voit déjà.
        let in_sight = self.in_sight();
        fresh.retain(|(root, _)| !(in_sight && *root == shown));
        if fresh.is_empty() || self.dnd {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |ws, _| ws.signal(fresh)).ok();
        })
        .detach();
    }

    /// La fenêtre est visible et a le clavier.
    fn in_sight(&self) -> bool {
        self.window_active && !crate::tray::hidden()
    }

    fn signal(&mut self, fresh: Vec<(PathBuf, Signal)>) {
        if self.dnd {
            return;
        }
        let shown = self.engine.root().to_path_buf();
        let several = self.slots.len() > 1;
        let mut items: Vec<(PathBuf, View, String, String)> = Vec::new();
        for (root, engine) in self.engines() {
            if self.in_sight() && root == shown {
                continue;
            }
            let prefix = if several { format!("{} · ", engine.name()) } else { String::new() };
            let mine: Vec<&Signal> = fresh.iter().filter(|(r, _)| *r == root).map(|(_, s)| s).collect();
            items.extend(engine.read(|s| {
                mine.iter()
                    .filter_map(|signal| match signal {
                        Signal::Decision(id) => {
                            let d = s.decisions.get(id).filter(|d| d.is_open())?;
                            let intent = s.intent_of(d);
                            let place = intent.and_then(|i| s.intents.get(&i)).map_or_else(|| "Maintenant".to_owned(), |i| i.title());
                            let view = intent.map_or(View::Screen(Destination::Atelier), View::Intent);
                            Some((root.clone(), view, format!("{prefix}{} · {place}", d.kind.label()), d.title.clone()))
                        }
                        Signal::Reply(id) => {
                            let intent = s.intents.get(id)?;
                            let said = intent.messages.iter().rev().find(|m| m.from == Actor::Manager)?;
                            Some((root.clone(), View::Intent(*id), format!("{prefix}Le manager a répondu · {}", intent.title()), said.text.replace("**", "")))
                        }
                    })
                    .collect::<Vec<_>>()
            }));
        }
        // Une décision et une réponse dans le même fil : la décision suffit.
        let replied = |title: &str| title.contains("Le manager a répondu");
        let decided: HashSet<(PathBuf, View)> = items.iter().filter(|(.., t, _)| !replied(t)).map(|(r, v, ..)| (r.clone(), *v)).collect();
        items.retain(|(root, view, title, _)| !(replied(title) && decided.contains(&(root.clone(), *view))));
        let Some(first) = items.first().cloned() else { return };
        let (title, text) = if items.len() == 1 {
            (first.2, first.3)
        } else {
            let list: Vec<&str> = items.iter().take(3).map(|(_, _, t, _)| t.as_str()).collect();
            (format!("Zyvro · {} choses t’attendent", items.len()), list.join(" · "))
        };
        self.last_notified = Some((first.0, first.1));
        if cfg!(debug_assertions) {
            println!("notification  {title} — {text}");
        }
        crate::tray::notify(&title, &text);
    }

    /// La fenêtre revient (icône ou notification) : après un clic sur une
    /// notification, elle s'ouvre sur ce qu'elle annonçait, dans son projet.
    pub(crate) fn reopen(&mut self, from_notification: bool, window: &mut Window, cx: &mut Context<Self>) {
        crate::tray::show_main();
        self.raised_at = Some(std::time::Instant::now());
        if from_notification && let Some((root, view)) = self.last_notified.take() {
            if let Some(i) = self.slots.iter().position(|s| s.root == root) {
                self.switch_project(i, window, cx);
            }
            match view {
                View::Intent(id) => self.select_intent(id, window, cx),
                other => self.set_view(other, window, cx),
            }
        }
        cx.notify();
    }

    /// Suit les changements d'un moteur : chaque événement (y compris venu
    /// d'un agent par MCP) redessine la fenêtre. S'arrête avec lui.
    fn listen(engine: &Arc<Engine>, cx: &mut Context<Self>) {
        let mut changes = engine.changes();
        cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |ws, cx| ws.refresh(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Montre un autre projet ouvert : le projet à l'écran garde ses parties
    /// (et ses agents) dans son onglet, et y retrouvera sa vue.
    pub(crate) fn switch_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == self.active_project || index >= self.slots.len() {
            return;
        }
        let Some(target) = self.slots[index].held.take() else { return };
        let crate::projects::Opened { engine, mcp, agents, view } = target;
        let previous = crate::projects::Opened {
            engine: std::mem::replace(&mut self.engine, engine),
            mcp: std::mem::replace(&mut self.mcp, mcp),
            agents: std::mem::replace(&mut self.agents, agents),
            view: Some(self.view),
        };
        self.slots[self.active_project].held = Some(previous);
        self.active_project = index;
        // Ce qui appartenait à l'autre projet ne suit pas.
        self.review = None;
        self.archived = None;
        self.confirm_revert = None;
        self.thread_seen = None;
        self.composer = None;
        self.knowledge_view = None;
        self.checks_form = None;
        let view = view.unwrap_or_else(|| self.default_view());
        self.set_view(view, window, cx);
        crate::projects::remember(&self.slots, self.active_project);
        self.refresh(cx);
    }

    /// « + » ou Ctrl O : choisir un dossier à ouvrir comme projet.
    pub(crate) fn choose_project(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Ouvrir comme projet".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(root) = paths.into_iter().next() else { return };
            let Some(window) = cx.update(|cx| cx.active_window()) else { return };
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |ws, cx| ws.add_project(root, window, cx)).ok();
                })
                .ok();
        })
        .detach();
    }

    /// Ouvre un projet de plus (ou montre celui qui l'est déjà).
    pub(crate) fn add_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.slots.iter().position(|s| crate::projects::same(&s.root, &root)) {
            self.switch_project(i, window, cx);
            return;
        }
        if self.slots.len() >= crate::projects::MAX_OPEN {
            self.notify("Trop de projets ouverts", &format!("Au plus {} : ferme un onglet d’abord (chacun garde son serveur et ses agents).", crate::projects::MAX_OPEN), cx);
            return;
        }
        match crate::projects::open(&root) {
            Ok(opened) => {
                Self::listen(&opened.engine, cx);
                let name = opened.engine.name();
                let root = opened.engine.root().to_path_buf();
                self.slots.push(crate::projects::Slot { root, name: name.clone(), held: Some(opened) });
                self.switch_project(self.slots.len() - 1, window, cx);
                self.notify(&format!("{name} ouvert"), "Ses agents travaillent aussi quand un autre projet est à l’écran.", cx);
            }
            Err(e) => self.notify("Ce dossier ne s’ouvre pas comme projet", &e, cx),
        }
    }

    /// Ferme l'onglet d'un projet : ses agents s'arrêtent, son serveur aussi.
    /// Le dernier projet reste ouvert.
    pub(crate) fn close_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.slots.len() < 2 || index >= self.slots.len() {
            return;
        }
        if index == self.active_project {
            let next = if index + 1 < self.slots.len() { index + 1 } else { index - 1 };
            self.switch_project(next, window, cx);
        }
        let slot = self.slots.remove(index);
        if index < self.active_project {
            self.active_project -= 1;
        }
        if let Some(opened) = slot.held {
            opened.agents.stop_all();
            self.attention.remove(&slot.root);
            drop(opened);
        }
        crate::projects::remember(&self.slots, self.active_project);
        self.notify(&format!("{} fermé", slot.name), "Ses agents sont arrêtés ; son journal garde tout. « + » le rouvre.", cx);
        self.refresh(cx);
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
            Action::Navigate(dest) => self.set_view(View::Screen(dest), window, cx),
            Action::TogglePalette => {
                self.menu_open = false;
                if self.palette.is_some() {
                    self.close_palette(window, cx);
                } else {
                    self.open_palette(window, cx);
                }
            }
            Action::ToggleAppMenu => {
                self.close_palette(window, cx);
                self.menu_open = !self.menu_open;
            }
            Action::Dismiss => {
                if self.menu_open {
                    self.menu_open = false;
                } else if self.palette.is_some() {
                    self.close_palette(window, cx);
                } else {
                    self.close_review(window, cx);
                }
            }
            Action::NewIntent => {
                self.set_view(View::NewIntent, window, cx);
                self.focus_composer(window, cx);
            }
            Action::ToggleAgents => {
                let paused = !self.agents.paused();
                self.agents.set_paused(paused);
                if paused {
                    self.notify("Agents suspendus", "Plus aucun lancement. Ceux qui travaillent finissent leur tâche.", cx);
                } else {
                    self.notify("Agents repris", "Le manager et les sessions repartent sur le travail en attente.", cx);
                }
            }
            Action::OpenProject => self.choose_project(cx),
            Action::ToggleDoNotDisturb => self.dnd = !self.dnd,
            Action::ZoomIn => self.set_zoom(self.zoom.zoom_in(), window),
            Action::ZoomOut => self.set_zoom(self.zoom.zoom_out(), window),
            Action::ZoomReset => self.set_zoom(Zoom::default(), window),
            Action::ToggleMaximize => window.zoom_window(),
            Action::Minimize => window.minimize_window(),
            Action::Quit => {
                self.agents.stop_all();
                for opened in self.slots.iter().filter_map(|s| s.held.as_ref()) {
                    opened.agents.stop_all();
                }
                crate::tray::remove();
                crate::instance::forget();
                cx.quit();
            }
        }
        cx.notify();
    }

    fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.close_palette(window, cx);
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
        if self.raised_at.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            self.alt_armed = false;
            return;
        }
        if alt_only {
            self.alt_armed = true;
        } else if self.alt_armed && !m.alt && !m.control && !m.shift && !m.platform {
            self.alt_armed = false;
            self.run(Action::ToggleAppMenu, window, cx);
        } else {
            self.alt_armed = false;
        }
    }

    /// Dans un fil (et dans l'Atelier), les touches affichées répondent à sa
    /// première décision ouverte ; pas pendant qu'on écrit.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.alt_armed = false;
        let m = event.keystroke.modifiers;
        if self.has_overlay() || m.control || m.alt || m.platform || self.composer.as_ref().is_some_and(|c| c.focused) {
            return;
        }
        let key = event.keystroke.key.to_lowercase();
        if self.review.is_some() {
            if self.review_key(&key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        let scope = match self.view {
            View::Intent(id) => Some(id),
            View::Screen(Destination::Atelier) => None,
            _ => return,
        };
        let hit = self.engine.read(|s| {
            let d = s.open_decisions().find(|d| s.intent_of(d) == scope)?;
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
        self.palette.is_some() || self.menu_open
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_active = window.is_window_active();
        // Pendant qu'on écrit un retour, « g » puis « n » sont des lettres, pas
        // un raccourci : « page » ne doit pas ouvrir le Projet.
        self.ensure_composer(window, cx);
        let typing = self.review.as_ref().is_some_and(|r| r.writing())
            || self.composer.as_ref().is_some_and(|c| c.focused)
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
            .on_action(cx.listener(|this, _: &act::GoAtelier, w, cx| this.run(go(Destination::Atelier), w, cx)))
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
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(match (self.review.is_some(), self.view) {
                                // La revue à côté du fil, quand la fenêtre est assez large.
                                (true, View::Intent(id)) if side_by_side(window) => div()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .child(div().flex_1().min_w(u(420.)).min_h_0().child(self.render_thread(id, true, cx)))
                                    .child(
                                        div()
                                            .id("review-panel")
                                            .w(relative(0.52))
                                            .min_w(u(480.))
                                            .flex_none()
                                            .h_full()
                                            .overflow_y_scroll()
                                            .border_l_1()
                                            .border_color(theme::border_subtle())
                                            .bg(theme::bg_panel())
                                            .child(self.render_review(true, window, cx)),
                                    ),
                                // L'avancement à côté du fil, toujours visible quand il y a des tâches.
                                (false, View::Intent(id)) if side_by_side(window) && self.read(|s| s.intents.get(&id).is_some_and(|i| !i.tasks.is_empty())) => div()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .child(div().flex_1().min_w(u(420.)).min_h_0().child(self.render_thread(id, true, cx)))
                                    .child(
                                        div()
                                            .w(u(440.))
                                            .flex_none()
                                            .h_full()
                                            .border_l_1()
                                            .border_color(theme::border_subtle())
                                            .bg(theme::bg_panel())
                                            .child(self.render_progress(id, cx)),
                                    ),
                                (false, View::Intent(id)) => div().flex_1().min_w_0().min_h_0().child(self.render_thread(id, false, cx)),
                                (false, View::NewIntent) => div().flex_1().min_w_0().min_h_0().child(self.render_new_intent(cx)),
                                (true, _) => div().flex_1().min_w_0().child(
                                    div().id("main").size_full().overflow_y_scroll().child(self.render_review(false, window, cx)),
                                ),
                                (false, View::Screen(_)) => div().flex_1().min_w_0().child(
                                    div().id("main").size_full().overflow_y_scroll().child(self.render_screen(cx)),
                                ),
                            })
                            .when_some(self.palette.as_ref(), |stage, (palette, _)| {
                                stage.child(scrim("palette-scrim", cx).child(palette.clone()))
                            })
                            .children(self.render_toast(cx)),
                    ),
            )
            .child(self.render_status_bar(cx))
            .when(self.menu_open, |root| root.child(self.render_app_menu(cx)))
    }
}

/// Assez de place pour le fil et la revue côte à côte (barre latérale, fil
/// de 420 px, revue de 480 px au moins, au zoom courant).
fn side_by_side(window: &Window) -> bool {
    window.viewport_size().width / window.rem_size() >= 1180. / REM_PX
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
