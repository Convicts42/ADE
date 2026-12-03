//! La feuille de route, côté humain : ajouter un jalon, le réécrire, le
//! ranger, le lancer, garder ou écarter ce que le manager propose, importer
//! la roadmap écrite dans le dépôt. Les mêmes outils que les agents
//! (`zyvro_roadmap_*`), avec les mêmes règles.

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window};
use serde_json::{Value, json};
use zyvro_core::Actor;
use zyvro_core::ids::{IntentId, MilestoneId};
use zyvro_core::roadmap::{self as rm, Horizon, MilestoneStatus};
use zyvro_core::tools;
use zyvro_engine::engine::now_ms;

use crate::workspace::Workspace;

/// Les champs de l'écran, pour savoir lequel a le clavier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Title,
    Goal,
    Scope,
    Criteria,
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
    pub(crate) scope: Entity<TextareaState>,
    /// Les critères de sortie, un par ligne.
    pub(crate) criteria: Entity<TextareaState>,
    /// Les jalons dont il dépend.
    pub(crate) depends_on: Vec<MilestoneId>,
    _subscriptions: Vec<Subscription>,
}

pub(crate) struct RoadmapView {
    pub(crate) editor: Option<Editor>,
    /// Écart en cours : l'étape et la raison.
    pub(crate) dropping: Option<(MilestoneId, Entity<InputState>, Subscription)>,
    /// Les étapes atteintes et écartées sont dépliées.
    pub(crate) show_closed: bool,
    pub(crate) focused: Option<Field>,
    /// Le pilote automatique se prépare : son budget (% de la semaine) et son heure d'arrêt.
    pub(crate) pilot_form: Option<(u8, Option<u8>)>,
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
            self.roadmap_view = Some(RoadmapView { editor: None, dropping: None, show_closed: false, focused: None, pilot_form: None });
        }
    }

    /// Ouvre ou change le formulaire du pilote automatique ; `None` le referme.
    pub(crate) fn set_pilot_form(&mut self, form: Option<(u8, Option<u8>)>, cx: &mut Context<Self>) {
        if let Some(v) = self.roadmap_view.as_mut() {
            v.pilot_form = form;
        }
        cx.notify();
    }

    /// Lance le pilote automatique : `budget` % de la semaine, jusqu'à la
    /// prochaine `stop` heure locale s'il y en a une.
    pub(crate) fn start_autopilot(&mut self, budget: u8, stop: Option<u8>, cx: &mut Context<Self>) {
        let until = stop.map(|h| next_local_hour(now_ms(), zyvro_engine::engine::local_offset_minutes(), h));
        let input = json!({ "action": "start", "budget": budget, "until": until });
        let when = stop.map_or_else(String::new, |h| format!(", jusqu’à {h} h"));
        if self.roadmap_call(tools::AUTOPILOT, input, Some(("Pilote automatique lancé", format!("{budget} % de ta semaine Claude au plus{when}. Tu retrouveras le résumé à ton retour."))), cx).is_some() {
            self.set_pilot_form(None, cx);
        }
    }

    pub(crate) fn stop_autopilot(&mut self, cx: &mut Context<Self>) {
        self.roadmap_call(tools::AUTOPILOT, json!({ "action": "stop" }), Some(("Pilote automatique arrêté", "Les intentions en cours continuent sous leur plafond.".to_owned())), cx);
    }

    /// Ouvre l'éditeur : vide pour ajouter dans `horizon`, rempli pour réécrire `id`.
    pub(crate) fn edit_milestone(&mut self, id: Option<MilestoneId>, horizon: Horizon, window: &mut Window, cx: &mut Context<Self>) {
        let item = id.and_then(|id| self.engine.read(|s| s.milestone(id).cloned()));
        let (horizon, title, goal, scope, criteria, depends_on) = match &item {
            Some(m) => {
                let criteria = m.criteria.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n");
                (m.horizon, m.title.clone(), m.goal.clone(), m.scope.clone(), criteria, m.depends_on.clone())
            }
            None => (horizon, String::new(), String::new(), String::new(), String::new(), Vec::new()),
        };
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Ce que le jalon livre, en quelques mots : « Système d’événements »").default_value(title));
        let area = |placeholder: &'static str, rows: (usize, usize), value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows.0, rows.1).placeholder(placeholder).default_value(value))
        };
        let goal = area("Ce qu’il apporte, en une ou deux phrases", (2, 6), goal, window, cx);
        let scope = area("Ce qui est dedans, ce qui reste dehors (facultatif)", (2, 6), scope, window, cx);
        let criteria = area("Un critère vérifiable par ligne : « les tests de désabonnement passent »", (3, 10), criteria, window, cx);
        let save_on_ctrl = |this: &mut Workspace, ctrl: bool, w: &mut Window, cx: &mut Context<Workspace>| {
            if ctrl {
                this.save_milestone(w, cx);
            }
        };
        let subscriptions = vec![
            watch(&title, Field::Title, window, cx, |this, _, w, cx| this.save_milestone(w, cx)),
            watch(&goal, Field::Goal, window, cx, save_on_ctrl),
            watch(&scope, Field::Scope, window, cx, save_on_ctrl),
            watch(&criteria, Field::Criteria, window, cx, save_on_ctrl),
        ];
        title.update(cx, |input, cx| input.focus(window, cx));
        self.open_roadmap_view();
        if let Some(view) = self.roadmap_view.as_mut() {
            view.dropping = None;
            view.editor = Some(Editor { id, horizon, opened_in: horizon, title, goal, scope, criteria, depends_on, _subscriptions: subscriptions });
        }
        cx.notify();
    }

    /// Ajoute ou retire un jalon des dépendances de celui qu'on écrit.
    pub(crate) fn toggle_milestone_dep(&mut self, dep: MilestoneId, cx: &mut Context<Self>) {
        if let Some(editor) = self.roadmap_view.as_mut().and_then(|v| v.editor.as_mut()) {
            if let Some(at) = editor.depends_on.iter().position(|d| *d == dep) {
                editor.depends_on.remove(at);
            } else {
                editor.depends_on.push(dep);
            }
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
        let scope = editor.scope.read(cx).value().trim().to_owned();
        let criteria: Vec<String> = editor.criteria.read(cx).value().lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        let deps: Vec<String> = editor.depends_on.iter().map(ToString::to_string).collect();
        let (tool, input): (&str, Value) = match edited {
            None => (tools::ROADMAP_ADD, json!({ "title": title, "goal": goal, "scope": scope, "criteria": criteria, "depends_on": deps, "horizon": horizon })),
            Some(id) => {
                let moved = self.engine.read(|s| s.milestone(id).is_some_and(|m| m.horizon != horizon));
                let mut input = json!({
                    "milestone": id, "title": title, "goal": goal, "scope": scope, "criteria": criteria, "depends_on": deps,
                    "note": "depuis la feuille de route"
                });
                if moved {
                    input["horizon"] = json!(horizon);
                }
                (tools::ROADMAP_UPDATE, input)
            }
        };
        match self.engine.call(&Actor::Human, tool, input) {
            Ok(out) => {
                let id = out["milestone"].as_str().unwrap_or("").to_owned();
                let what = if edited.is_some() { "réécrit" } else { "ajouté" };
                self.notify_success(&format!("Jalon {id} {what}"), &title, cx);
                self.close_roadmap_form(window, cx);
            }
            Err(e) if e.to_string().contains("rien ne change") => self.close_roadmap_form(window, cx),
            Err(e) => self.notify_error("Jalon refusé", &e.to_string(), cx),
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
            MilestoneStatus::Reached => format!("{id} atteint"),
            _ => format!("{id} : {}", status.label()),
        };
        let reason = (status == MilestoneStatus::Reached).then_some("Dit atteint par l’humain");
        self.roadmap_call(tools::ROADMAP_UPDATE, json!({ "milestone": id, "status": status, "reason": reason }), Some((&title, String::new())), cx);
    }

    pub(crate) fn start_dropping_milestone(&mut self, id: MilestoneId, window: &mut Window, cx: &mut Context<Self>) {
        let proposed = self.engine.read(|s| s.milestone(id).is_some_and(|m| m.status == MilestoneStatus::Proposed));
        let hint = if proposed { "Pourquoi tu l’écartes (facultatif)" } else { "Pourquoi il ne sert plus, en une phrase" };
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
        if self.roadmap_call(tools::ROADMAP_UPDATE, input, Some((&format!("{id} écarté"), String::new())), cx).is_some() {
            self.close_roadmap_form(window, cx);
        }
    }

    /// Ouvre l'intention d'un jalon, avec tout son contrat, et va dans son fil :
    /// le manager la planifie jusqu'à ses critères de sortie. Le contrat est signé
    /// d'Atlas Editor, comme quand le pilote lance le jalon : ce n'est pas ton message.
    pub(crate) fn launch_milestone(&mut self, id: MilestoneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.engine.read(|s| s.milestone(id).map(rm::intent_text)) else { return };
        let out = match self.engine.call(&Actor::System, tools::INTENT_SUBMIT, json!({ "text": text, "milestone": id })) {
            Ok(out) => out,
            Err(e) => return self.notify_error("Feuille de route", &e.to_string(), cx),
        };
        if let Some(intent) = out["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok()) {
            self.select_intent(intent, window, cx);
        }
    }

    /// Demande au manager une première feuille de route : ses jalons arrivent proposés.
    /// Le manager propose la feuille de route du projet, ou sa suite quand elle
    /// a déjà des jalons (il la reçoit avec sa consigne).
    pub(crate) fn ask_manager_for_roadmap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.engine.read(|s| !s.roadmap.is_empty()) {
            let text = "Propose la suite de la feuille de route de ce projet : 2 à 5 jalons (zyvro_roadmap_add), d’après le dépôt, sa carte, ce qui est déjà livré et ce qui reste ouvert \
(la feuille de route t’est donnée plus bas). Chacun est ce qu’une intention livrera en entier, avec son objectif, son périmètre, ses critères de sortie vérifiables \
et les jalons dont il dépend, rangés en Maintenant, Ensuite et Plus tard. Ne reprends ni ce qui est atteint ni ce qui est déjà ouvert. \
Pas de tâche isolée ni de reste de tâche comme jalon. Ne planifie aucune tâche : je garderai ou écarterai tes propositions.";
            self.submit_roadmap_intent(text, window, cx);
            return;
        }
        let text = "Propose une feuille de route pour ce projet, d’après le dépôt, sa carte et ce que tu sais : des jalons (zyvro_roadmap_add), \
chacun ce qu’une intention livrera en entier, avec son objectif, son périmètre, ses critères de sortie vérifiables et les jalons dont il dépend, \
rangés en Maintenant, Ensuite et Plus tard. Pas de tâche isolée ni de reste de tâche comme jalon : rattache-les au jalon qu’ils complètent. \
Ne planifie aucune tâche : je garderai ou écarterai tes propositions.";
        self.submit_roadmap_intent(text, window, cx);
    }

    /// La roadmap écrite dans le dépôt devient celle d'Atlas Editor : le manager en
    /// propose les jalons, puis une tâche retire les fichiers, qui feraient doublon.
    pub(crate) fn import_roadmap(&mut self, files: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let list = files.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ");
        let text = format!(
            "Reprends la roadmap écrite dans le dépôt ({list}) dans la feuille de route d’Atlas Editor, qui la remplace. \
Pour chaque jalon encore à faire, propose un jalon (zyvro_roadmap_add) : objectif, périmètre, critères de sortie vérifiables, dépendances, horizon (le prochain en Maintenant). \
Un reste d’un jalon presque fini (une preuve à consigner, une vérification) ne fait pas un jalon : intègre-le à un critère du jalon qui le suit, ou dis-le-moi. \
Les jalons déjà livrés ne sont pas à reprendre. Puis propose une tâche qui supprime ces fichiers et ce qui y renvoie (README, carte du projet, autres documents) : la feuille de route d’Atlas Editor est désormais la seule."
        );
        self.submit_roadmap_intent(&text, window, cx);
    }

    fn submit_roadmap_intent(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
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
            Some(m) => (format!("{intent} rattachée au jalon {m}"), String::new()),
            None => (format!("{intent} détachée de la feuille de route"), String::new()),
        };
        self.roadmap_call(tools::INTENT_UPDATE, json!({ "intent": intent, "milestone": value }), Some((&done.0, done.1)), cx);
    }
}

/// Les fichiers de roadmap du dépôt (`ROADMAP.md`, `docs/roadmap*.md`…), relatifs à
/// sa racine, avec leur vraie casse.
pub(crate) fn repo_roadmap_files(root: &std::path::Path) -> Vec<String> {
    let is_roadmap = |name: &str| {
        let lower = name.to_lowercase();
        lower.starts_with("roadmap") && lower.ends_with(".md")
    };
    let list = |dir: &std::path::Path| -> Vec<(String, bool)> {
        std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(Result::ok).map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir())).collect())
            .unwrap_or_default()
    };
    let mut found = Vec::new();
    for (name, is_dir) in list(root) {
        if !is_dir && is_roadmap(&name) {
            found.push(name);
        } else if is_dir && matches!(name.to_lowercase().as_str(), "doc" | "docs") {
            found.extend(list(&root.join(&name)).into_iter().filter(|(f, d)| !d && is_roadmap(f)).map(|(f, _)| format!("{name}/{f}")));
        }
    }
    found.sort();
    found
}

/// La prochaine fois qu'il sera `hour` h pile, heure locale (ms Unix).
pub(crate) fn next_local_hour(now: u64, offset_minutes: i32, hour: u8) -> u64 {
    const DAY: i64 = 86_400_000;
    let shift = i64::from(offset_minutes) * 60_000;
    let local = now as i64 + shift;
    let mut target = local - local.rem_euclid(DAY) + i64::from(hour) * 3_600_000;
    if target <= local {
        target += DAY;
    }
    (target - shift) as u64
}

#[cfg(test)]
mod pilot_tests {
    #[test]
    fn the_stop_hour_is_the_next_one() {
        let day = 20_000 * 86_400_000u64;
        // 23 h à Paris (22 h UTC) : 8 h, c'est demain à 7 h UTC.
        assert_eq!(super::next_local_hour(day + 22 * 3_600_000, 60, 8), day + 86_400_000 + 7 * 3_600_000);
        // 6 h à Paris : 8 h, c'est aujourd'hui.
        assert_eq!(super::next_local_hour(day + 5 * 3_600_000, 60, 8), day + 7 * 3_600_000);
    }
}
