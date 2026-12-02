//! L'écran Savoir, côté humain : chercher, ajouter, corriger, retirer. Les
//! mêmes outils que les agents (`zyvro_knowledge_*`), avec les mêmes règles ;
//! l'humain peut tout corriger, y compris ses propres décisions.

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, ScrollHandle, Subscription, Window};
use serde_json::{Value, json};
use zyvro_core::Actor;
use zyvro_core::ids::KnowledgeId;
use zyvro_core::knowledge::KnowledgeKind;
use zyvro_core::tools;

use crate::workspace::Workspace;

/// Les champs de l'écran, pour savoir lequel a le clavier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Query,
    HistoryQuery,
    Title,
    Body,
    Tags,
    Reason,
}

/// Ajout d'une entrée (`id` vide) ou correction d'une entrée existante.
pub(crate) struct Editor {
    pub(crate) id: Option<KnowledgeId>,
    pub(crate) kind: KnowledgeKind,
    pub(crate) title: Entity<InputState>,
    pub(crate) body: Entity<TextareaState>,
    pub(crate) tags: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// Les trois faces de la Mémoire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectTab {
    /// Ce qui a été livré, du plus récent au plus ancien.
    History,
    /// Décisions, conventions, faits, leçons.
    Knowledge,
    /// La carte du dépôt donnée aux agents.
    Map,
}

/// Histoire montrée d'abord ; « Plus » en ajoute autant.
pub(crate) const HISTORY_PAGE: usize = 40;

pub(crate) struct KnowledgeView {
    pub(crate) tab: ProjectTab,
    pub(crate) history_query: Entity<InputState>,
    pub(crate) history_shown: usize,
    pub(crate) query: Entity<InputState>,
    pub(crate) editor: Option<Editor>,
    /// Retrait en cours : l'entrée et la raison.
    pub(crate) retiring: Option<(KnowledgeId, Entity<InputState>, Subscription)>,
    pub(crate) show_retired: bool,
    pub(crate) focused: Option<Field>,
    /// Le défilement de la carte du projet, bornée en hauteur.
    pub(crate) map_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl KnowledgeView {
    /// Un champ a le clavier : les raccourcis à lettres se taisent.
    pub(crate) fn typing(&self) -> bool {
        self.focused.is_some()
    }
}

/// Suit le clavier d'un champ ; `on_enter` réagit à Entrée (`secondary` : Ctrl).
fn watch<S>(
    input: &Entity<S>,
    field: Field,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    on_enter: fn(&mut Workspace, bool, &mut Window, &mut Context<Workspace>),
) -> Subscription
where
    S: gpui_kit::EventEmitter<InputEvent> + 'static,
{
    cx.subscribe_in(input, window, move |this, _, event: &InputEvent, window, cx| {
        let Some(view) = this.knowledge_view.as_mut() else { return };
        match event {
            InputEvent::Focus => view.focused = Some(field),
            InputEvent::Blur if view.focused == Some(field) => view.focused = None,
            InputEvent::PressEnter { secondary, .. } => on_enter(this, *secondary, window, cx),
            _ => {}
        }
        cx.notify();
    })
}

impl Workspace {
    pub(crate) fn open_knowledge_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.knowledge_view.is_some() {
            return;
        }
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Chercher dans le savoir : quelques mots ou une phrase"));
        let history_query = cx.new(|cx| InputState::new(window, cx).placeholder("Chercher dans l’histoire : un mot du titre, d’une tâche, de son résumé, I-12, T-40…"));
        let subscriptions = vec![
            watch(&query, Field::Query, window, cx, |_, _, _, _| {}),
            watch(&history_query, Field::HistoryQuery, window, cx, |_, _, _, _| {}),
        ];
        self.knowledge_view = Some(KnowledgeView {
            tab: ProjectTab::History,
            history_query,
            history_shown: HISTORY_PAGE,
            query,
            editor: None,
            retiring: None,
            show_retired: false,
            focused: None,
            map_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        });
    }

    /// Ouvre l'éditeur : vide pour ajouter, rempli pour corriger `id`.
    pub(crate) fn edit_knowledge(&mut self, id: Option<KnowledgeId>, window: &mut Window, cx: &mut Context<Self>) {
        let entry = id.and_then(|id| self.engine.read(|s| s.knowledge.iter().find(|k| k.id == id).cloned()));
        let (kind, title, body, tags) = match &entry {
            Some(k) => (k.kind, k.title.clone(), k.body.clone(), k.tags.join(", ")),
            None => (KnowledgeKind::Convention, String::new(), String::new(), String::new()),
        };
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Ce qu’il faut retenir, en une ligne").default_value(title));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .placeholder("Court et vérifiable : quoi, pourquoi, comment s’en servir.")
                .default_value(body)
        });
        let tags = cx.new(|cx| InputState::new(window, cx).placeholder("ui, tests, rust").default_value(tags));
        let subscriptions = vec![
            watch(&title, Field::Title, window, cx, |this, _, w, cx| this.save_knowledge(w, cx)),
            watch(&body, Field::Body, window, cx, |this, ctrl, w, cx| {
                if ctrl {
                    this.save_knowledge(w, cx);
                }
            }),
            watch(&tags, Field::Tags, window, cx, |this, _, w, cx| this.save_knowledge(w, cx)),
        ];
        title.update(cx, |input, cx| input.focus(window, cx));
        if let Some(view) = self.knowledge_view.as_mut() {
            view.retiring = None;
            view.editor = Some(Editor { id, kind, title, body, tags, _subscriptions: subscriptions });
        }
        cx.notify();
    }

    pub(crate) fn set_project_tab(&mut self, tab: ProjectTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.knowledge_view.as_mut() {
            view.tab = tab;
            view.editor = None;
            view.retiring = None;
            view.focused = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Ctrl F : le clavier va à la recherche de la Mémoire (celle de l'histoire
    /// ou du savoir ; depuis la carte, celle du savoir). Ailleurs, rien.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.knowledge_view.as_mut() else { return };
        if view.tab == ProjectTab::Map {
            view.tab = ProjectTab::Knowledge;
        }
        let input = if view.tab == ProjectTab::History { view.history_query.clone() } else { view.query.clone() };
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn show_more_history(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.knowledge_view.as_mut() {
            view.history_shown += HISTORY_PAGE;
        }
        cx.notify();
    }

    pub(crate) fn set_editor_kind(&mut self, kind: KnowledgeKind, cx: &mut Context<Self>) {
        if let Some(editor) = self.knowledge_view.as_mut().and_then(|v| v.editor.as_mut()) {
            editor.kind = kind;
        }
        cx.notify();
    }

    /// Ferme l'éditeur ou le retrait en cours ; sinon rend le clavier à la fenêtre.
    pub(crate) fn close_knowledge_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.knowledge_view.as_mut() {
            view.editor = None;
            view.retiring = None;
            view.focused = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn save_knowledge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.knowledge_view.as_ref().and_then(|v| v.editor.as_ref()) else { return };
        let (edited, kind) = (editor.id, editor.kind);
        let title = editor.title.read(cx).value().trim().to_owned();
        let body = editor.body.read(cx).value().trim().to_owned();
        let tags: Vec<String> = editor.tags.read(cx).value().split(',').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect();
        let (tool, input): (&str, Value) = match edited {
            None => (tools::KNOWLEDGE_RECORD, json!({ "kind": kind, "title": title, "body": body, "tags": tags })),
            Some(id) => (tools::KNOWLEDGE_UPDATE, json!({ "id": id, "title": title, "body": body, "tags": tags, "note": "depuis la Mémoire" })),
        };
        match self.engine.call(&Actor::Human, tool, input) {
            Ok(out) => {
                let id = out["knowledge"].as_str().unwrap_or("").to_owned();
                let what = if edited.is_some() { "corrigée" } else { "ajoutée" };
                self.notify(&format!("Savoir {id} {what}"), &title, cx);
                self.close_knowledge_form(window, cx);
            }
            Err(e) => self.notify("Savoir refusé", &e.to_string(), cx),
        }
    }

    pub(crate) fn start_retiring(&mut self, id: KnowledgeId, window: &mut Window, cx: &mut Context<Self>) {
        let reason = cx.new(|cx| InputState::new(window, cx).placeholder("Pourquoi elle ne vaut plus, en une phrase"));
        let subscription = watch(&reason, Field::Reason, window, cx, |this, _, w, cx| this.confirm_retire(w, cx));
        reason.update(cx, |input, cx| input.focus(window, cx));
        if let Some(view) = self.knowledge_view.as_mut() {
            view.editor = None;
            view.retiring = Some((id, reason, subscription));
        }
        cx.notify();
    }

    pub(crate) fn confirm_retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, reason, _)) = self.knowledge_view.as_ref().and_then(|v| v.retiring.as_ref()) else { return };
        let (id, reason) = (*id, reason.read(cx).value().trim().to_owned());
        match self.engine.call(&Actor::Human, tools::KNOWLEDGE_RETIRE, json!({ "id": id, "reason": reason })) {
            Ok(_) => {
                self.notify_success("Entrée de savoir retirée", &reason, cx);
                self.close_knowledge_form(window, cx);
            }
            Err(e) => self.notify("Retrait refusé", &e.to_string(), cx),
        }
    }

    pub(crate) fn toggle_retired(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.knowledge_view.as_mut() {
            view.show_retired = !view.show_retired;
        }
        cx.notify();
    }
}
