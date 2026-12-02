//! La feuille de route, côté humain : ajouter, réécrire, ranger, lancer,
//! garder ou écarter ce que le manager propose. Les mêmes outils que les
//! agents (`zyvro_roadmap_*`), avec les mêmes règles.

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window};
use serde_json::{Value, json};
use zyvro_core::Actor;
use zyvro_core::ids::{IntentId, MilestoneId};
use zyvro_core::roadmap::{self as rm, Horizon, MilestoneStatus};
use zyvro_core::tools;

use crate::workspace::Workspace;

/// Les champs de l'écran, pour savoir lequel a le clavier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Title,
    Goal,
    Reason,
}

/// Ajout d'une étape (`id` vide) ou réécriture d'une étape existante.
pub(crate) struct Editor {
    pub(crate) id: Option<MilestoneId>,
    pub(crate) horizon: Horizon,
    /// La section où l'éditeur s'est ouvert : il y reste quand l'horizon change.
    pub(crate) opened_in: Horizon,
    pub(crate) title: Entity<InputState>,
    pub(crate) goal: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}

pub(crate) struct RoadmapView {
    pub(crate) editor: Option<Editor>,
    /// Écart en cours : l'étape et la raison.
    pub(crate) dropping: Option<(MilestoneId, Entity<InputState>, Subscription)>,
    /// Les étapes atteintes et écartées sont dépliées.
    pub(crate) show_closed: bool,
    pub(crate) focused: Option<Field>,
}

impl RoadmapView {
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
        let Some(view) = this.roadmap_view.as_mut() else { return };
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
    pub(crate) fn open_roadmap_view(&mut self) {
        if self.roadmap_view.is_none() {
            self.roadmap_view = Some(RoadmapView { editor: None, dropping: None, show_closed: false, focused: None });
        }
    }

    /// Ouvre l'éditeur : vide pour ajouter dans `horizon`, rempli pour réécrire `id`.
    pub(crate) fn edit_milestone(&mut self, id: Option<MilestoneId>, horizon: Horizon, window: &mut Window, cx: &mut Context<Self>) {
        let item = id.and_then(|id| self.engine.read(|s| s.milestone(id).cloned()));
        let (horizon, title, goal) = match &item {
            Some(m) => (m.horizon, m.title.clone(), m.goal.clone()),
            None => (horizon, String::new(), String::new()),
        };
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Ce que le projet veut atteindre, en quelques mots").default_value(title));
        let goal = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder("Ce qu’on pourra constater : « une partie se reprend sur une autre machine sans perte »")
                .default_value(goal)
        });
        let subscriptions = vec![
            watch(&title, Field::Title, window, cx, |this, _, w, cx| this.save_milestone(w, cx)),
            watch(&goal, Field::Goal, window, cx, |this, ctrl, w, cx| {
                if ctrl {
                    this.save_milestone(w, cx);
                }
            }),
        ];
        title.update(cx, |input, cx| input.focus(window, cx));
        self.open_roadmap_view();
        if let Some(view) = self.roadmap_view.as_mut() {
            view.dropping = None;
            view.editor = Some(Editor { id, horizon, opened_in: horizon, title, goal, _subscriptions: subscriptions });
        }
        cx.notify();
    }

    pub(crate) fn set_milestone_horizon(&mut self, horizon: Horizon, cx: &mut Context<Self>) {
        if let Some(editor) = self.roadmap_view.as_mut().and_then(|v| v.editor.as_mut()) {
            editor.horizon = horizon;
        }
        cx.notify();
    }

    /// Ferme l'éditeur ou l'écart en cours ; rend le clavier à la fenêtre.
    pub(crate) fn close_roadmap_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.roadmap_view.as_mut() {
            view.editor = None;
            view.dropping = None;
            view.focused = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn save_milestone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.roadmap_view.as_ref().and_then(|v| v.editor.as_ref()) else { return };
        let (edited, horizon) = (editor.id, editor.horizon);
        let title = editor.title.read(cx).value().trim().to_owned();
        let goal = editor.goal.read(cx).value().trim().to_owned();
        let (tool, input): (&str, Value) = match edited {
            None => (tools::ROADMAP_ADD, json!({ "title": title, "goal": goal, "horizon": horizon })),
            Some(id) => {
                let moved = self.engine.read(|s| s.milestone(id).is_some_and(|m| m.horizon != horizon));
                let mut input = json!({ "milestone": id, "title": title, "goal": goal, "note": "depuis la feuille de route" });
                if moved {
                    input["horizon"] = json!(horizon);
                }
                (tools::ROADMAP_UPDATE, input)
            }
        };
        match self.engine.call(&Actor::Human, tool, input) {
            Ok(out) => {
                let id = out["milestone"].as_str().unwrap_or("").to_owned();
                let what = if edited.is_some() { "réécrite" } else { "ajoutée" };
                self.notify_success(&format!("Étape {id} {what}"), &title, cx);
                self.close_roadmap_form(window, cx);
            }
            Err(e) if e.to_string().contains("rien ne change") => self.close_roadmap_form(window, cx),
            Err(e) => self.notify_error("Étape refusée", &e.to_string(), cx),
        }
    }

    /// Un appel d'outil de la feuille de route, au nom de l'humain ; le refus est dit.
    fn roadmap_call(&mut self, tool: &str, input: Value, done: Option<(&str, String)>, cx: &mut Context<Self>) -> Option<Value> {
        match self.engine.call(&Actor::Human, tool, input) {
            Ok(out) => {
                if let Some((title, text)) = done {
                    self.notify_success(title, &text, cx);
                }
                cx.notify();
                Some(out)
            }
            Err(e) => {
                self.notify_error("Feuille de route", &e.to_string(), cx);
                None
            }
        }
    }

    /// Monte ou descend une étape dans son horizon.
    pub(crate) fn shift_milestone(&mut self, id: MilestoneId, up: bool, cx: &mut Context<Self>) {
        let after = self.engine.read(|s| {
            let m = s.milestone(id)?;
            let order: Vec<MilestoneId> = rm::in_horizon(&s.roadmap, m.horizon).filter(|o| o.is_open() == m.is_open()).map(|o| o.id).collect();
            let at = order.iter().position(|o| *o == id)?;
            if up {
                // Juste après celle qui précède la précédente, ou en tête.
                (at > 0).then(|| if at >= 2 { order[at - 2].to_string() } else { String::new() })
            } else {
                order.get(at + 1).map(ToString::to_string)
            }
        });
        if let Some(after) = after {
            self.roadmap_call(tools::ROADMAP_UPDATE, json!({ "milestone": id, "after": after }), None, cx);
        }
    }

    pub(crate) fn move_milestone(&mut self, id: MilestoneId, horizon: Horizon, cx: &mut Context<Self>) {
        self.roadmap_call(tools::ROADMAP_UPDATE, json!({ "milestone": id, "horizon": horizon }), Some((&format!("{id} passe en « {} »", horizon.label()), String::new())), cx);
    }

    /// Garder une proposition, dire une étape atteinte, la rouvrir.
    pub(crate) fn set_milestone_status(&mut self, id: MilestoneId, status: MilestoneStatus, cx: &mut Context<Self>) {
        let title = match status {
            MilestoneStatus::Active => format!("{id} dans la feuille de route"),
            MilestoneStatus::Reached => format!("{id} atteinte"),
            _ => format!("{id} : {}", status.label()),
        };
        let reason = (status == MilestoneStatus::Reached).then_some("Dite atteinte par l’humain");
        self.roadmap_call(tools::ROADMAP_UPDATE, json!({ "milestone": id, "status": status, "reason": reason }), Some((&title, String::new())), cx);
    }

    pub(crate) fn start_dropping_milestone(&mut self, id: MilestoneId, window: &mut Window, cx: &mut Context<Self>) {
        let proposed = self.engine.read(|s| s.milestone(id).is_some_and(|m| m.status == MilestoneStatus::Proposed));
        let hint = if proposed { "Pourquoi tu l’écartes (facultatif)" } else { "Pourquoi elle ne sert plus, en une phrase" };
        let reason = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let subscription = watch(&reason, Field::Reason, window, cx, |this, _, w, cx| this.confirm_drop_milestone(w, cx));
        reason.update(cx, |input, cx| input.focus(window, cx));
        if let Some(view) = self.roadmap_view.as_mut() {
            view.editor = None;
            view.dropping = Some((id, reason, subscription));
        }
        cx.notify();
    }

    pub(crate) fn confirm_drop_milestone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, reason, _)) = self.roadmap_view.as_ref().and_then(|v| v.dropping.as_ref()) else { return };
        let (id, reason) = (*id, reason.read(cx).value().trim().to_owned());
        let reason = (!reason.is_empty()).then_some(reason);
        let input = json!({ "milestone": id, "status": "dropped", "reason": reason });
        if self.roadmap_call(tools::ROADMAP_UPDATE, input, Some((&format!("{id} écartée"), String::new())), cx).is_some() {
            self.close_roadmap_form(window, cx);
        }
    }

    /// Ouvre l'intention d'une étape et va dans son fil : le manager la planifie.
    pub(crate) fn launch_milestone(&mut self, id: MilestoneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.engine.read(|s| s.milestone(id).map(rm::intent_text)) else { return };
        let out = self.roadmap_call(tools::INTENT_SUBMIT, json!({ "text": text, "milestone": id }), None, cx);
        if let Some(intent) = out.and_then(|o| o["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok())) {
            self.select_intent(intent, window, cx);
        }
    }

    /// Demande au manager une première feuille de route : ses étapes arrivent proposées.
    pub(crate) fn ask_manager_for_roadmap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = "Propose une feuille de route pour ce projet : d’après le dépôt, sa carte et ce que tu sais, \
quelques étapes durables (zyvro_roadmap_add), rangées en Maintenant, Ensuite et Plus tard, chacune avec ce qui comptera comme atteint. \
Ne planifie aucune tâche : je garderai ou écarterai tes propositions.";
        let out = self.roadmap_call(tools::INTENT_SUBMIT, json!({ "text": text }), None, cx);
        if let Some(intent) = out.and_then(|o| o["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok())) {
            self.select_intent(intent, window, cx);
        }
    }

    pub(crate) fn toggle_closed_milestones(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.roadmap_view.as_mut() {
            view.show_closed = !view.show_closed;
        }
        cx.notify();
    }

    /// Rattache l'intention à une étape, ou la détache (`None`).
    pub(crate) fn link_intent(&mut self, intent: IntentId, milestone: Option<MilestoneId>, cx: &mut Context<Self>) {
        let value = milestone.map_or_else(String::new, |m| m.to_string());
        let done = match milestone {
            Some(m) => (format!("{intent} rattachée à {m}"), String::new()),
            None => (format!("{intent} détachée de la feuille de route"), String::new()),
        };
        self.roadmap_call(tools::INTENT_UPDATE, json!({ "intent": intent, "milestone": value }), Some((&done.0, done.1)), cx);
    }
}
