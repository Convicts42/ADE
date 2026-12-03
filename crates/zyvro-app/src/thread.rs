//! Le fil d'une intention : la conversation avec le manager, et ce qui s'y
//! rattache dans l'ordre du temps — plans et leurs tâches en direct,
//! décisions tranchées, livraison. Ce qui t'attend n'est pas perdu dans le
//! fil : la décision la plus importante est ancrée au-dessus du champ (« Ton
//! tour »), les autres se parcourent depuis elle.
//!
//! « Maintenant » montre ce qui ne relève d'aucune intention : ce qu'Atlas Editor a
//! fait seul, les agents au travail.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::base::input::{Input, InputEvent, InputState, MoveUp, Search, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Div, ElementId, Entity, FontWeight, SharedString, Stateful, Subscription, Window, anchored, deferred, div, px, relative, svg};
use serde_json::json;
use zyvro_core::decision::{Decision, DecisionKind, Variant};
use zyvro_core::roadmap::MilestoneStatus;
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::text::format_moment;
use zyvro_core::tools;
use zyvro_core::work::{Flag, GateKind, GateState, Intent, IntentStatus, Lane, Message, Stage, Task};
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::{local_offset_minutes, now_ms};
use zyvro_engine::{AgentInfo, AgentKind};

use crate::actions as act;
use crate::assets::{GLYPH_AT, GLYPH_CLIP};
use crate::decisions::{CARD_RADIUS, TurnCtx, event_icon, event_line, resolved_line, resolver, turn_order};
use crate::markdown;
use crate::screens::{empty_state, mono};
use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind, PillLead};
use crate::workspace::{View, Workspace};

/// Marges latérales de la colonne du fil, de son en-tête et du champ (maquette : 48 px).
const GUTTER: f32 = 48.;
/// ZMessage : deux colonnes fixes pour tout le fil, cadre ou pas. La marque
/// à 13 px du bord, le texte à 41 px.
const MSG_PAD: f32 = 13.;
/// La marque d'un auteur (20 px), et l'écart jusqu'à son nom.
const AUTHOR: f32 = sp::S8;
const AUTHOR_GAP: f32 = sp::S4;
/// Ce qui prolonge un message (plan, événements) s'aligne sur son texte.
const AUTHOR_COL: f32 = MSG_PAD + AUTHOR + AUTHOR_GAP;
/// Un message plus long que ça (en lignes estimées) se replie.
const LONG_MESSAGE_LINES: usize = 14;
/// Ce qu'on montre d'un message replié, en lignes.
const FOLDED_LINES: f32 = 10.;
/// Caractères par ligne, pour estimer la hauteur d'un message.
const CHARS_PER_LINE: usize = 90;
/// Sous cette distance du bas (px), tu lis la fin du fil : il suit ce qui arrive.
const BOTTOM_SLACK: f32 = 48.;
/// La colonne de l'accueil d'une nouvelle intention.
const WELCOME_WIDTH: f32 = 640.;
/// Le bilan du manager, dans la carte de livraison : ses premiers blocs.
const DELIVERY_BLOCKS: usize = 3;
/// Le bouton « Envoyer » du champ (maquette : 34 px, il tient dans le champ).
const SEND_H: f32 = 34.;
/// Les boutons icône du champ et de l'en-tête.
const ICON_BOX: f32 = sp::S10;
/// La puce de l'étape, au plus : un long titre est coupé.
const LINK_CHIP_MAX_W: f32 = 320.;
/// La colonne de l'identifiant d'une tâche dans la carte du plan.
const TASK_ID_COL: f32 = 44.;
/// Les petites barres d'état en haut à droite de la carte du plan.
const SEG_W: f32 = 22.;
const SEG_H: f32 = 4.;
/// Le fondu au bas de la zone qui défile.
const FADE_H: f32 = 28.;
/// Ce qu'une citation reprend d'un message, au plus (caractères).
const QUOTE_MAX: usize = 600;
/// Un brouillon est écrit sur le disque après ce temps sans frappe.
const DRAFT_SAVE: Duration = Duration::from_millis(600);

/// Le champ pour écrire au manager, et ce que le fil retient entre deux
/// images : brouillons par vue, renommage, menus, recherche, décision montrée.
pub(crate) struct Composer {
    /// La vue que sert le champ.
    pub(crate) view: View,
    field: Option<Field>,
    /// Le clavier est dans un champ du fil (message, titre, recherche) : les touches sont des lettres.
    pub(crate) focused: bool,
    field_focused: bool,
    /// Ce qui était écrit dans chaque fil quitté, retrouvé au retour (et au lancement suivant).
    pub(crate) drafts: HashMap<View, String>,
    rename: Option<Rename>,
    /// Le menu « … » de l'en-tête est ouvert.
    menu: bool,
    /// Quand il s'est refermé (un clic hors du menu, peut-être sur « … » lui-même).
    menu_closed_at: Option<Instant>,
    /// Le menu de l'étape de la feuille de route (la puce de l'en-tête) est ouvert.
    link_menu: bool,
    link_menu_closed_at: Option<Instant>,
    /// Le menu du plafond de l'intention (la puce de l'en-tête) est ouvert.
    cap_menu: bool,
    cap_menu_closed_at: Option<Instant>,
    /// « Abandonner » attend ta confirmation.
    pub(crate) confirm_drop: Option<IntentId>,
    /// Les messages longs dépliés, par intention et date.
    expanded: HashSet<(IntentId, u64)>,
    /// La décision que montre la carte « Ton tour », par intention.
    turn: HashMap<IntentId, DecisionId>,
    /// Le menu « @ » (mentionner une tâche) est ouvert.
    mention: bool,
    /// La recherche dans le fil (Ctrl+F).
    find: Option<Find>,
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

/// La recherche dans le fil : le texte cherché, l'occurrence courante, et où
/// chaque occurrence se trouve (l'élément du fil où défiler).
struct Find {
    input: Entity<InputState>,
    focused: bool,
    current: usize,
    targets: Vec<usize>,
    /// Le texte a changé : on défile jusqu'à la première occurrence au prochain rendu.
    scroll: bool,
    _subscription: Subscription,
}

impl Composer {
    fn new(view: View, drafts: HashMap<View, String>) -> Self {
        Self {
            view,
            field: None,
            focused: false,
            field_focused: false,
            drafts,
            rename: None,
            menu: false,
            menu_closed_at: None,
            link_menu: false,
            link_menu_closed_at: None,
            cap_menu: false,
            cap_menu_closed_at: None,
            confirm_drop: None,
            expanded: HashSet::new(),
            turn: HashMap::new(),
            mention: false,
            find: None,
        }
    }

    /// Les brouillons de ce projet, y compris ce qui est dans le champ en ce moment.
    pub(crate) fn drafts_now(&self, cx: &gpui_kit::App) -> HashMap<View, String> {
        let mut drafts = self.drafts.clone();
        if let Some(field) = &self.field {
            let text = field.input.read(cx).value().to_string();
            if text.trim().is_empty() {
                drafts.remove(&self.view);
            } else {
                drafts.insert(self.view, text);
            }
        }
        drafts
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

    /// Un menu ou une bannière du fil est ouvert : Échap le ferme d'abord, les touches de décision se taisent.
    pub(crate) fn has_popup(&self) -> bool {
        self.menu || self.link_menu || self.cap_menu || self.confirm_drop.is_some() || self.mention
    }

    /// Ferme le menu ou la bannière ouverts ; `false` s'il n'y en avait pas.
    pub(crate) fn close_popup(&mut self) -> bool {
        let now = Some(Instant::now());
        if self.confirm_drop.take().is_some() {
            return true;
        }
        if self.mention {
            self.mention = false;
            return true;
        }
        for (open, closed_at) in [
            (&mut self.menu, &mut self.menu_closed_at),
            (&mut self.link_menu, &mut self.link_menu_closed_at),
            (&mut self.cap_menu, &mut self.cap_menu_closed_at),
        ] {
            if *open {
                *open = false;
                *closed_at = now;
                return true;
            }
        }
        false
    }

    fn input(&self) -> Option<&Entity<TextareaState>> {
        self.field.as_ref().map(|f| &f.input)
    }

    fn refresh_focus(&mut self) {
        self.focused = self.field_focused || self.rename.as_ref().is_some_and(|r| r.focused) || self.find.as_ref().is_some_and(|f| f.focused);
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
    /// Le modèle et l'effort de sa session.
    choice: zyvro_core::models::Choice,
    /// Ses vérifications attendent que celles d'une autre tâche finissent.
    checks_queued: bool,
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
fn thread_items(s: &zyvro_core::ProjectState, intent: &Intent, checks_now: Option<TaskId>) -> Vec<Item> {
    let mut items: Vec<Item> = intent.messages.iter().cloned().map(Item::Message).collect();
    items.extend(s.decisions.values().filter(|d| s.intent_of(d) == Some(intent.id)).map(|d| Item::Decision(Box::new(d.clone()))));
    let mut plans: BTreeMap<u64, Vec<PlanRow>> = BTreeMap::new();
    for task in intent.tasks.iter().filter_map(|t| s.tasks.get(t)) {
        let waits_for = s.overlap_blocker(task).filter(|_| task.stage == Stage::Ready && !s.in_flight(task));
        let dropped = intent.status == IntentStatus::Dropped;
        let held = crate::sidebar::idle_ready(s, task);
        let checking = [GateKind::Build, GateKind::Tests, GateKind::Format].iter().any(|g| task.gates.get(*g) == GateState::Running);
        let checks_queued = checking && checks_now != Some(task.id);
        let choice = zyvro_core::models::for_session(s, task);
        plans.entry(task.created_at).or_default().push(PlanRow { task: task.clone(), flag: s.effective_flag(task), waits_for, dropped, held, choice, checks_queued });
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

/// L'heure locale d'un instant, en heures et minutes.
fn clock(ms: u64) -> (i64, i64) {
    let local = ms as i64 + i64::from(local_offset_minutes()) * 60_000;
    let minutes = local.rem_euclid(86_400_000) / 60_000;
    (minutes / 60, minutes % 60)
}

/// « 14:02 » aujourd'hui, « hier à 9 h » ou « ven. 4 déc. à 9 h » au-delà.
fn stamp(at: u64, now: u64) -> String {
    let offset = local_offset_minutes();
    if zyvro_core::text::local_day(at, offset) == zyvro_core::text::local_day(now, offset) {
        let (h, m) = clock(at);
        format!("{h:02}:{m:02}")
    } else {
        format_moment(at, now, offset)
    }
}

/// Des chemins joints à un message : relatifs au projet s'ils y sont, entre
/// backticks (un chemin avec des espaces reste un seul chemin).
fn attached_paths(root: &std::path::Path, paths: &[std::path::PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.strip_prefix(root).map_or_else(|_| p.display().to_string(), |r| r.to_string_lossy().replace('\\', "/")))
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Le repère d'un nouveau jour dans le fil : un trait, le jour au milieu.
fn day_rule(label: String) -> Div {
    let line = || div().flex_1().h(u(1.)).bg(theme::hairline());
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(MSG_PAD))
        .text_size(u(text::XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_tertiary())
        .child(line())
        .child(div().flex_none().child(label))
        .child(line())
}

/// « à 14 h 02 » aujourd'hui, « hier à 9 h » au-delà.
fn at_time(at: u64, now: u64) -> String {
    let offset = local_offset_minutes();
    if zyvro_core::text::local_day(at, offset) == zyvro_core::text::local_day(now, offset) {
        match clock(at) {
            (h, 0) => format!("à {h} h"),
            (h, m) => format!("à {h} h {m:02}"),
        }
    } else {
        format_moment(at, now, offset)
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
    /// Toutes ses tâches sont encore proposées (le plan attend d'être lancé).
    proposed: bool,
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
            self.out.push(div().pl(u(AUTHOR_COL)).flex().flex_col().gap(u(sp::S2)).children(group).into_any_element());
        }
    }

    /// La place qu'aura le prochain bloc parmi les enfants du fil.
    fn next(&mut self) -> usize {
        self.flush();
        self.out.len()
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

/// Où se trouve une décision portée par une carte du fil.
#[derive(Default)]
struct Hosts {
    /// Décision de plan (ou de livraison) → l'élément du fil qui la porte.
    rows: HashMap<DecisionId, usize>,
}

impl Workspace {
    /// Prépare le champ de la vue affichée : le brouillon de la vue quittée est
    /// gardé, celui de la vue montrée revient.
    pub(crate) fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view;
        let wanted = matches!(view, View::Intent(_) | View::NewIntent);
        if self.composer.is_none() {
            let root = self.engine.root().to_path_buf();
            let drafts = self.drafts.remove(&root).unwrap_or_default();
            self.composer = Some(Composer::new(view, drafts));
        }
        let Some(composer) = self.composer.as_mut() else { return };
        if composer.view == view && composer.field.is_some() == wanted {
            return;
        }
        // On écrivait dans le fil quitté : on écrit encore dans celui qu'on ouvre.
        let was_typing = composer.field_focused;
        composer.park(cx);
        composer.view = view;
        composer.rename = None;
        composer.menu = false;
        composer.mention = false;
        composer.confirm_drop = None;
        composer.find = None;
        composer.field_focused = false;
        composer.refresh_focus();
        if !wanted {
            return;
        }
        let draft = composer.drafts.get(&view).cloned().unwrap_or_default();
        let (placeholder, rows) = match view {
            View::NewIntent => ("Décris le résultat que tu veux, en langage courant…", (3, 12)),
            _ => ("Écris au manager…", (1, 10)),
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
                InputEvent::Change => this.save_drafts_soon(cx),
                _ => {}
            }
            cx.notify();
        });
        if let Some(c) = self.composer.as_mut() {
            c.field = Some(Field { input: input.clone(), _subscription: subscription });
        }
        // L'accueil n'a qu'un sujet, son champ : le clavier y va d'emblée.
        if view == View::NewIntent || was_typing {
            input.update(cx, |i, cx| i.focus(window, cx));
            self.set_field_focus(true);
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
    /// Ce qui est déjà écrit n'est jamais remplacé : le texte s'ajoute au curseur.
    fn prefill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.composer.as_ref().and_then(Composer::input).cloned() else { return };
        if !input.read(cx).value().trim().is_empty() {
            self.insert_in_composer(text, window, cx);
            return;
        }
        let text = text.to_owned();
        input.update(cx, |i, cx| {
            let len = text.len();
            i.set_value(text, window, cx);
            i.set_selected_range(len..len, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    /// Écrit les brouillons de tous les projets sur le disque, un instant après la dernière frappe.
    pub(crate) fn save_drafts_soon(&mut self, cx: &mut Context<Self>) {
        self.drafts_seq += 1;
        let seq = self.drafts_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_SAVE).await;
            this.update(cx, |ws, cx| {
                if ws.drafts_seq == seq {
                    ws.save_drafts(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Écrit tout de suite les brouillons de tous les projets.
    pub(crate) fn save_drafts(&mut self, cx: &mut Context<Self>) {
        let mut all = self.drafts.clone();
        if let Some(c) = &self.composer {
            all.insert(self.engine.root().to_path_buf(), c.drafts_now(cx));
        }
        crate::projects::remember_drafts(&all);
    }

    /// Insère du texte au curseur (une tâche mentionnée, un fichier joint), séparé de ce qui précède.
    fn insert_in_composer(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.composer.as_ref().and_then(Composer::input).cloned() else { return };
        let text = text.to_owned();
        input.update(cx, |i, cx| {
            let value = i.value();
            let cursor = i.cursor().min(value.len());
            let glued = value[..cursor].chars().next_back().is_some_and(|c| !c.is_whitespace());
            i.insert(if glued { format!(" {text}") } else { text }, window, cx);
            i.focus(window, cx);
        });
        if let Some(c) = self.composer.as_mut() {
            c.mention = false;
        }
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
        self.save_drafts_soon(cx);
        if let Some(id) = sent {
            self.select_intent(id, window, cx);
            // La suite se dit dans son fil : le clavier y reste.
            self.ensure_composer(window, cx);
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    /// ↑ dans un champ vide : ton dernier message revient, pour le corriger ou le renvoyer.
    /// (Appelé avant le champ : ne rien faire lui laisse la flèche.)
    fn recall_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.composer.as_ref().and_then(Composer::input).cloned() else { return };
        let last = match self.view {
            View::Intent(id) if input.read(cx).value().is_empty() => {
                self.read(|s| s.intents.get(&id).and_then(|i| i.messages.iter().rev().find(|m| m.from == Actor::Human).map(|m| m.text.clone())))
            }
            _ => None,
        };
        if let Some(text) = last {
            cx.stop_propagation();
            self.prefill(&text, window, cx);
        }
    }

    /// Échap dans le champ : ferme le menu « @ », sinon rend le clavier au fil ;
    /// le brouillon reste (« / » ou Entrée y reviennent).
    fn composer_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer.as_mut() else { return };
        if c.mention {
            c.mention = false;
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Le trombone : un sélecteur de fichiers ; leurs chemins (relatifs au projet) vont dans le texte.
    fn attach_files(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Joindre au message".into()) });
        let root = self.engine.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let text = attached_paths(&root, &paths);
            if text.is_empty() {
                return;
            }
            let Some(window) = cx.update(|cx| cx.active_window()) else { return };
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |ws, cx| ws.insert_in_composer(&text, window, cx)).ok();
                })
                .ok();
        })
        .detach();
    }

    /// Des fichiers déposés sur le champ : leurs chemins (relatifs au projet) rejoignent le message.
    fn drop_on_composer(&mut self, paths: &gpui_kit::ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let text = attached_paths(self.engine.root(), paths.paths());
        if !text.is_empty() {
            self.insert_in_composer(&text, window, cx);
        }
    }

    /// Retire une tâche proposée du plan, avant son lancement : le plan se repropose sans elle.
    fn remove_from_plan(&mut self, task: TaskId, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::TASK_UPDATE, json!({ "task": task, "close": "Retirée du plan par toi, avant son lancement" })) {
            Ok(_) => self.notify_success(&format!("{task} retirée du plan"), "Le plan se lance sans elle ; écris au manager s’il faut la remplacer.", cx),
            Err(e) => self.notify_error("Retrait refusé", &e.to_string(), cx),
        }
        cx.notify();
    }

    pub(crate) fn revert_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        self.confirm_revert = None;
        self.agents.revert_intent(id);
        self.notify("Annulation des fusions", "Atlas Editor annule les fusions de cette intention dans la branche principale ; le résultat arrive dans le fil.", cx);
    }

    pub(crate) fn drop_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            c.confirm_drop = None;
        }
        match self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" })) {
            Ok(_) => self.notify("Intention abandonnée", "Ses tâches ne seront pas lancées. Son fil reste lisible.", cx),
            Err(e) => self.notify("Refusé", &e.to_string(), cx),
        }
    }

    // -----------------------------------------------------------------------
    // « Ton tour » : la décision montrée, et le passage de l'une à l'autre
    // -----------------------------------------------------------------------

    /// La décision que montre (et que sert au clavier) la carte « Ton tour » d'une intention.
    pub(crate) fn turn_decision(&self, intent: IntentId) -> Option<DecisionId> {
        let order = self.engine.read(|s| turn_order(s, intent));
        let picked = self.composer.as_ref().and_then(|c| c.turn.get(&intent)).filter(|d| order.contains(d)).copied();
        picked.or_else(|| order.first().copied())
    }

    /// Passe à la décision suivante (ou précédente) qui t'attend dans ce fil.
    pub(crate) fn step_turn(&mut self, intent: IntentId, delta: isize, cx: &mut Context<Self>) {
        let order = self.engine.read(|s| turn_order(s, intent));
        if order.is_empty() {
            return;
        }
        let at = self.turn_decision(intent).and_then(|d| order.iter().position(|o| *o == d)).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(order.len() as isize) as usize;
        if let Some(c) = self.composer.as_mut() {
            c.turn.insert(intent, order[next]);
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Recherche dans le fil (Ctrl+F)
    // -----------------------------------------------------------------------

    /// Ouvre la barre de recherche du fil (ou y remet le clavier).
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::Intent(_)) {
            return;
        }
        let Some(c) = self.composer.as_mut() else { return };
        if let Some(f) = &c.find {
            let input = f.input.clone();
            input.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher dans le fil"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    if let Some(f) = this.composer.as_mut().and_then(|c| c.find.as_mut()) {
                        f.current = 0;
                        f.scroll = true;
                    }
                }
                InputEvent::PressEnter { shift, .. } => this.step_find(if *shift { -1 } else { 1 }, cx),
                InputEvent::Focus | InputEvent::Blur => {
                    let on = matches!(event, InputEvent::Focus);
                    if let Some(c) = this.composer.as_mut() {
                        if let Some(f) = c.find.as_mut() {
                            f.focused = on;
                        }
                        c.refresh_focus();
                    }
                }
            }
            let _ = window;
            cx.notify();
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        c.find = Some(Find { input, focused: true, current: 0, targets: Vec::new(), scroll: false, _subscription: subscription });
        c.refresh_focus();
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            c.find = None;
            c.refresh_focus();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// L'occurrence suivante (ou précédente), et le fil défile jusqu'à elle.
    fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(f) = self.composer.as_mut().and_then(|c| c.find.as_mut()) else { return };
        if f.targets.is_empty() {
            return;
        }
        let n = f.targets.len() as isize;
        f.current = (f.current as isize + delta).rem_euclid(n) as usize;
        let target = f.targets[f.current];
        self.thread_scroll.scroll_to_top_of_item(target);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Renommage et menu de l'en-tête
    // -----------------------------------------------------------------------

    /// Renomme l'intention affichée (F2, menu « … », clic sur le titre).
    pub(crate) fn rename_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Intent(id) = self.view else { return };
        let Some(current) = self.read(|s| s.intents.get(&id).map(Intent::title)) else { return };
        self.start_rename(id, current, window, cx);
    }

    pub(crate) fn start_rename(&mut self, id: IntentId, current: String, window: &mut Window, cx: &mut Context<Self>) {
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

    fn toggle_link_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            let just_closed = c.link_menu_closed_at.is_some_and(|at| at.elapsed() < Duration::from_millis(250));
            c.link_menu = !c.link_menu && !just_closed;
        }
        cx.notify();
    }

    fn close_link_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut().filter(|c| c.link_menu) {
            c.link_menu = false;
            c.link_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn toggle_cap_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut() {
            let just_closed = c.cap_menu_closed_at.is_some_and(|at| at.elapsed() < Duration::from_millis(250));
            c.cap_menu = !c.cap_menu && !just_closed;
        }
        cx.notify();
    }

    fn close_cap_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer.as_mut().filter(|c| c.cap_menu) {
            c.cap_menu = false;
            c.cap_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn set_intent_cap(&mut self, intent: IntentId, cap: u8, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::INTENT_BUDGET, json!({ "intent": intent, "cap": cap })) {
            Ok(_) => self.notify_success(&format!("{intent} : plafond {}", zyvro_core::budget::cap_label(cap)), "", cx),
            Err(e) => self.notify_error("Plafond", &e.to_string(), cx),
        }
        cx.notify();
    }

    /// La puce du budget : ce que l'intention a consommé de la semaine Claude
    /// sur son plafond, colorée près du plafond ; son menu change le plafond.
    fn budget_chip(&self, intent: &Intent, archived: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        use zyvro_core::budget::{self, CAP_CHOICES, Share};
        let id = intent.id;
        let rates = self.agents.rates();
        let live = self.agents.live_units().get(&id).copied().unwrap_or_default();
        let (spent, cap, reached) = self.engine.read(|s| {
            let totals = budget::spent(s, id);
            (Share::new(totals.claude_units + live.0, totals.codex_units + live.1, &rates), budget::cap(s, id), budget::reached(s, id))
        });
        let closed = intent.status.is_closed() || archived;
        if closed && spent.claude_units == 0 {
            return None;
        }
        let used = if cap > 0 { spent.claude / f64::from(cap) } else { 0.0 };
        let tone = if reached || used >= 1.0 {
            Some(Tone::Danger)
        } else if used >= budget::WARN_SHARE {
            Some(Tone::Drift)
        } else {
            None
        };
        let label = if cap > 0 {
            format!("{} / {} %", zyvro_core::quota::format_percent(spent.claude), cap)
        } else {
            format!("{} · sans plafond", zyvro_core::quota::format_percent(spent.claude))
        };
        let chip = ui::state_pill(label, tone, PillLead::Icon(IconName::Gauge));
        let tip = format!(
            "Consommé : {}. {}",
            spent.label(&rates),
            if cap > 0 { format!("Plafond : {} ; au plafond, plus aucune session ne part pour elle.", budget::cap_label(cap)) } else { "Aucun plafond.".to_owned() }
        );
        let open = !closed && self.composer.as_ref().is_some_and(|c| c.cap_menu);
        let menu = open.then(|| {
            let items: Vec<AnyElement> = std::iter::once(0)
                .chain(CAP_CHOICES)
                .filter(|c| *c != cap)
                .map(|c| {
                    let label = if c == 0 { "Sans plafond".to_owned() } else { format!("Plafond : {c} % de la semaine") };
                    ui::menu_item(ElementId::Name(format!("cap-{c}").into()), IconName::Gauge, label, false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close_cap_menu(cx);
                            this.set_intent_cap(id, c, cx);
                        }))
                        .into_any_element()
                })
                .collect();
            div().absolute().top(u(sp::S9)).left_0().child(deferred(
                anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(px(sp::S4)).child(
                    ui::menu(items).id("cap-menu").occlude().on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_cap_menu(cx))),
                ),
            ))
        });
        Some(
            div()
                .relative()
                .flex_none()
                .child(
                    div()
                        .id("thread-budget")
                        .rounded_full()
                        .tooltip(ui::tooltip(tip))
                        .when(!closed, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)).on_click(cx.listener(|this, _, _, cx| this.toggle_cap_menu(cx))))
                        .child(chip),
                )
                .children(menu)
                .into_any_element(),
        )
    }

    /// La puce de l'étape que sert l'intention, et son menu : ouvrir la feuille
    /// de route, rattacher à une autre étape, détacher. Sans étape, un lien
    /// discret pour en choisir une (s'il y en a).
    fn milestone_chip(&self, intent: &Intent, archived: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = intent.id;
        // La feuille de route est celle du moteur, même pour une intention archivée.
        let (linked, choices) = self.engine.read(|s| {
            let linked = intent.milestone.and_then(|m| s.milestone(m)).map(|m| (m.id, m.title.clone(), m.status));
            let choices: Vec<(zyvro_core::ids::MilestoneId, String, zyvro_core::roadmap::Horizon)> =
                s.roadmap.iter().filter(|m| m.status == MilestoneStatus::Active).map(|m| (m.id, m.title.clone(), m.horizon)).collect();
            (linked, choices)
        });
        if linked.is_none() && (archived || choices.is_empty()) {
            return None;
        }
        let open = self.composer.as_ref().is_some_and(|c| c.link_menu);
        let chip = match &linked {
            Some((m, title, status)) => {
                let tone = if *status == MilestoneStatus::Reached { Tone::Success } else { Tone::Accent };
                ui::state_pill(format!("{m} · {title}"), Some(tone), PillLead::Icon(IconName::Flag)).max_w(u(LINK_CHIP_MAX_W)).overflow_hidden()
            }
            None => ui::state_pill("Rattacher à un jalon", None, PillLead::Icon(IconName::Flag)),
        };
        let current = linked.as_ref().map(|(m, ..)| *m);
        let menu = open.then(|| {
            let mut items: Vec<AnyElement> = vec![
                ui::menu_item("link-open-roadmap", IconName::Flag, "Ouvrir la feuille de route", false)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.close_link_menu(cx);
                        this.run(crate::actions::go(zyvro_core::Destination::Roadmap), w, cx);
                    }))
                    .into_any_element(),
            ];
            if !archived {
                for (m, title, horizon) in choices.iter().filter(|(m, ..)| Some(*m) != current) {
                    let m = *m;
                    items.push(
                        ui::menu_item(ElementId::Name(format!("link-{m}").into()), IconName::ChevronRight, format!("{m} · {title} ({})", horizon.label()), false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_link_menu(cx);
                                this.link_intent(id, Some(m), cx);
                            }))
                            .into_any_element(),
                    );
                }
                if current.is_some() {
                    items.push(
                        ui::menu_item("link-none", IconName::Close, "Détacher de la feuille de route", true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_link_menu(cx);
                                this.link_intent(id, None, cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
            div().absolute().top(u(sp::S9)).left_0().child(deferred(
                anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(px(sp::S4)).child(
                    ui::menu(items).id("link-menu").occlude().on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_link_menu(cx))),
                ),
            ))
        });
        Some(
            div()
                .relative()
                .flex_none()
                .child(
                    div()
                        .id("thread-milestone")
                        .cursor_pointer()
                        .rounded_full()
                        .hover(|s| s.opacity(0.85))
                        .tooltip(ui::tooltip(if linked.is_some() { "Le jalon de la feuille de route que sert cette intention" } else { "Dire quel jalon de la feuille de route elle sert" }))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_link_menu(cx)))
                        .child(chip),
                )
                .children(menu)
                .into_any_element(),
        )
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
        let checks_now = self.agents.checks_now();
        let data = self.read(|s| {
            let intent = s.intents.get(&id)?.clone();
            let items = thread_items(s, &intent, checks_now);
            // Tout ce que l'intention a coûté (manager et relectures compris), comme dans l'histoire.
            let mut totals = s.costs.intents.get(&intent.id).copied().unwrap_or_default();
            if let Some(c) = s.chapters.get(&intent.id) {
                totals.merge(&c.totals);
            }
            let titles: BTreeMap<_, _> = s.tasks.values().map(|t| (t.id, t.title.clone())).collect();
            let merged = intent.tasks.iter().filter(|t| s.tasks.get(t).is_none_or(|t| t.done() && !t.withdrawn())).count();
            let withdrawn = intent.tasks.iter().filter(|t| s.tasks.get(t).is_some_and(Task::withdrawn)).count();
            // Ce qui t'attend, dans l'ordre de « Ton tour ».
            let turn: Vec<Decision> = turn_order(s, intent.id).into_iter().filter_map(|d| s.decisions.get(&d).cloned()).collect();
            // Les plans lancés : leurs tâches et l'heure du lancement.
            let launches: Vec<(Vec<String>, u64)> = s
                .decisions
                .values()
                .filter(|d| d.kind == DecisionKind::Plan && s.intent_of(d) == Some(intent.id))
                .filter_map(|d| d.resolution.as_ref().filter(|r| r.answer.starts_with("launch")).map(|r| (plan_task_ids(d), r.at)))
                .collect();
            let stats = Stats {
                merged,
                total: intent.tasks.len() - withdrawn,
                tokens: totals.tokens.billable(),
                duration: intent.finished_at.unwrap_or(now).saturating_sub(intent.created_at),
                finished: intent.finished_at.is_some(),
                proposed: !intent.tasks.is_empty() && intent.tasks.iter().all(|t| s.tasks.get(t).is_some_and(|t| t.stage == Stage::Draft)),
            };
            Some((intent, items, titles, stats, turn, launches))
        });
        let blocker = self.agents.start_blocker();
        let Some((intent, mut items, titles, stats, turn, launches)) = data else {
            return empty_state(IconName::Info, None, "Intention introuvable", "Elle n’est ni en mémoire ni dans le journal de ce projet.")
                .child(
                    div().pt(u(sp::S6)).flex().gap(u(sp::S4)).child(
                        ui::button("missing-back", "Revenir", ButtonKind::Secondary, None, false)
                            .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::Back, w, cx))),
                    )
                    .child(
                        ui::button("missing-now", "Aller à Maintenant", ButtonKind::Ghost, None, false)
                            .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::Navigate(zyvro_core::Destination::Atelier), w, cx))),
                    ),
                )
                .into_any_element();
        };
        let manager = agents.iter().find(|a| a.kind == AgentKind::Manager && a.target == id.to_string()).cloned();
        let sessions: BTreeMap<String, AgentInfo> =
            agents.iter().filter(|a| a.kind != AgentKind::Manager).map(|a| (a.target.clone(), a.clone())).collect();
        let root = self.engine.root().to_path_buf();
        let initials = self.snapshot.me.initials.clone();

        // La recherche : le texte cherché et l'occurrence courante.
        let (query, current) = match self.composer.as_ref().and_then(|c| c.find.as_ref()) {
            Some(f) => (Some(f.input.read(cx).value().to_string()).filter(|q| !q.trim().is_empty()), f.current),
            None => (None, 0),
        };

        // Du nouveau dans le fil : on descend le voir, si tu lisais déjà la fin (et ne cherchais pas).
        let seen = (self.view, items.len() * 2 + usize::from(manager.is_some()));
        if self.thread_seen != Some(seen) {
            let same_thread = self.thread_seen.is_some_and(|(v, _)| v == self.view);
            let (offset, max) = (self.thread_scroll.offset(), self.thread_scroll.max_offset());
            let at_bottom = -offset.y >= max.y - px(BOTTOM_SLACK);
            self.thread_seen = Some(seen);
            if (!same_thread || at_bottom) && query.is_none() {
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
        let bilan = intent.messages.iter().rev().find(|m| m.from == Actor::Manager).map(|m| m.text.clone());
        // Le contrat d'un jalon lancé, ou la demande de « Proposer la suite », ouvre
        // le fil au nom de la feuille de route, pas au tien : ce qu'il en dit.
        let from_roadmap = |m: &Message| -> Option<&'static str> {
            use zyvro_core::roadmap::{is_launch_text, is_proposal_request};
            let launched = intent.milestone.is_some() && (m.from == Actor::System || is_launch_text(&m.text));
            match () {
                _ if m.at != intent.created_at || !matches!(m.from, Actor::Human | Actor::System) => None,
                _ if is_proposal_request(&m.text) => Some("Jalons demandés"),
                _ if launched => Some("Jalon lancé"),
                _ => None,
            }
        };

        let mut rows = Rows::default();
        let mut hosts = Hosts::default();
        let mut targets: Vec<usize> = Vec::new();
        // Les permissions déjà traitées : une ligne qui les compte, dépliable.
        let mut noise: Vec<&Decision> = Vec::new();
        // Un fil qui dure plusieurs jours : un repère à chaque nouveau jour.
        let offset = local_offset_minutes();
        let today = zyvro_core::text::local_day(now, offset);
        let mut last_day: Option<i64> = None;
        for (ix, item) in items.iter().enumerate() {
            if let Item::Decision(d) = item
                && !d.is_open()
                && d.kind.is_permission()
            {
                noise.push(d);
                continue;
            }
            self.flush_noise(&mut noise, &mut rows, now, cx);
            let day = zyvro_core::text::local_day(item.at(), offset);
            if last_day.is_some_and(|d| d != day) {
                rows.block(day_rule(zyvro_core::text::day_heading(day, today)));
            }
            last_day = Some(day);
            match item {
                Item::Message(m) if matches!(m.from, Actor::Human | Actor::Manager) || from_roadmap(m).is_some() => {
                    let found = query.as_deref().map_or(0, |q| markdown::count_matches(&m.text, q));
                    let at = rows.next();
                    let local = (current >= targets.len() && current < targets.len() + found).then(|| current - targets.len());
                    targets.extend(std::iter::repeat_n(at, found));
                    let opts = markdown::Options { query: query.clone().filter(|_| found > 0), current: local, root: Some(root.clone()) };
                    rows.block(self.message_row(id, m, from_roadmap(m), &initials, opts, now, cx));
                }
                Item::Message(m) => rows.event(event_line(event_icon(IconName::Cube, theme::text_tertiary()), markdown::plain_text(&m.text))),
                // Ce qui t'attend se tranche sur la carte « Ton tour » ; plan et livraison gardent leur carte.
                Item::Decision(d) if d.kind == DecisionKind::Delivery && d.is_open() => {
                    let at = rows.block(self.delivery_card(d, stats, bilan.as_deref(), cx));
                    hosts.rows.insert(d.id, at);
                }
                Item::Decision(d) if d.kind == DecisionKind::Delivery => {
                    rows.block(div().pl(u(AUTHOR_COL)).child(delivery_done(d, stats, now)));
                }
                Item::Decision(d) if d.is_open() => {}
                Item::Decision(d) => rows.event(resolved_line(d, now)),
                Item::Plan(at, tasks) => {
                    let decision = attached.get(&ix).copied();
                    let ids: Vec<String> = tasks.iter().map(|r| r.task.id.to_string()).collect();
                    let launched = launches.iter().find(|(l, _)| l.iter().any(|t| ids.contains(t))).map(|(_, at)| *at);
                    let card = self.plan_card(tasks, decision, *at, launched, beside, &sessions, open_task, now, cx);
                    let row = rows.block(div().pl(u(AUTHOR_COL)).child(card));
                    if let Some(d) = decision {
                        hosts.rows.insert(d.id, row);
                    }
                }
            }
        }
        self.flush_noise(&mut noise, &mut rows, now, cx);
        if let Some(b) = blocker.as_ref().filter(|_| !stuck.is_empty()) {
            rows.block(div().pl(u(AUTHOR_COL)).child(self.held_bar(&stuck, b, beside, cx)));
        }
        if let Some(m) = &manager {
            let stop = (!archived).then(|| {
                ui::button_icon("manager-stop", IconName::Pause, "Arrêter", ButtonKind::Ghost, true)
                    .tooltip(ui::tooltip("Arrête son tour ; écris-lui pour qu’il reprenne"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.agents.stop_manager(id) {
                            this.notify_success("Manager arrêté", "Écris-lui dans le fil pour qu’il reprenne.", cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            });
            // Écrit pendant son tour : il le lira au suivant, et le dit.
            if intent.messages.iter().skip(intent.manager_read).any(|m| m.from == Actor::Human) {
                rows.event(event_line(event_icon(IconName::Clock, theme::text_tertiary()), "Ton dernier message lui arrivera à la fin de ce tour.".to_owned()));
            }
            rows.block(manager_working(m, now, stop));
        } else if intent.awaits_manager() {
            let missing = self.agents.missing_cli(self.agents.manager_provider());
            match missing {
                Some(why) if self.agents.config().enabled => {
                    let provider = self.agents.manager_provider();
                    rows.block(div().pl(u(AUTHOR_COL)).child(self.missing_cli_bar(provider, why, beside, cx)));
                }
                _ => {
                    let why = if !self.agents.config().enabled {
                        "les agents sont désactivés (ZYVRO_AGENTS=off)".to_owned()
                    } else if self.agents.paused() {
                        "les agents sont suspendus".to_owned()
                    } else {
                        self.agents.manager_wait(id).unwrap_or_else(|| "il répond dès qu’il est libre".to_owned())
                    };
                    rows.event(event_line(event_icon(IconName::Clock, theme::text_tertiary()), format!("En attente du manager : {why}")));
                }
            }
        }
        let rows = rows.finish();

        // La recherche retient où sont ses occurrences ; un texte nouveau mène à la première.
        if let Some(f) = self.composer.as_mut().and_then(|c| c.find.as_mut()) {
            f.current = f.current.min(targets.len().saturating_sub(1));
            if f.scroll && !targets.is_empty() {
                self.thread_scroll.scroll_to_top_of_item(targets[f.current]);
            }
            f.scroll = false;
            f.targets = targets;
        }

        // « Ton tour » : la décision choisie (ou la plus importante), ancrée au-dessus du champ.
        let picked = self.turn_decision(id);
        let at = picked.and_then(|p| turn.iter().position(|d| d.id == p)).unwrap_or(0);
        // Pendant qu'on écrit, les lettres vont au champ : les touches des réponses ne s'affichent pas.
        let keys = !self.typing();
        let turn_card = (!archived).then(|| turn.get(at)).flatten().map(|d| {
            let compact = hosts.rows.get(&d.id).copied();
            let ctx = TurnCtx {
                anchored: true,
                keys,
                pager: (turn.len() > 1).then_some((at, turn.len(), id)),
                compact,
                task_title: d.task.and_then(|t| titles.get(&t).cloned()),
                now,
            };
            self.turn_card(d, ctx, cx)
        });

        let header = self.thread_header(&intent, stats, archived, manager.is_some() || !sessions.is_empty(), beside, now, cx);
        let find_bar = self.find_bar(cx);
        let dock = if archived {
            closed_note("Archivée : ce fil est relu depuis le journal, en lecture seule. Pour y donner une suite, décris-la dans une nouvelle intention.")
        } else if intent.status == IntentStatus::Dropped {
            closed_note("Intention abandonnée : son fil reste lisible, ses tâches ne seront pas lancées.")
        } else {
            let tasks: Vec<(TaskId, String)> = intent.tasks.iter().map(|t| (*t, titles.get(t).cloned().unwrap_or_default())).collect();
            div()
                .flex_none()
                .w_full()
                .max_w(u(size::READING + 2. * GUTTER))
                .mx_auto()
                .px(u(GUTTER))
                .pt(u(sp::S4))
                .pb(u(sp::S7))
                .flex()
                .flex_col()
                .gap(u(sp::S5))
                .children(turn_card)
                .child(self.composer_bar(false, &tasks, cx))
                .into_any_element()
        };

        let body = div()
            .id("thread")
            .flex()
            .flex_col()
            .items_center()
            .gap(u(sp::S8))
            .px(u(GUTTER))
            .pt(u(sp::S2))
            .pb(u(sp::S10))
            .children(rows.into_iter().map(|row| div().w_full().max_w(u(size::READING)).child(row)));

        // Remonté loin dans le fil : un bouton ramène aux derniers messages.
        let scrolled_up = {
            let (offset, max) = (self.thread_scroll.offset(), self.thread_scroll.max_offset());
            max.y > px(0.) && -offset.y < max.y - px(BOTTOM_SLACK * 6.)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .child(header)
            .children(find_bar)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // La molette redessine : le bouton « Derniers messages » suit la position.
                    .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                    .child(ui::scroll_y("thread-scrollbar", &self.thread_scroll, body))
                    .child(div().absolute().left_0().right_0().bottom_0().h(u(FADE_H)).bg(theme::fade_to_app()))
                    .children(scrolled_up.then(|| {
                        div().absolute().bottom(u(sp::S6)).left_0().right_0().flex().justify_center().child(
                            ui::button_icon("thread-latest", IconName::ChevronDown, "Derniers messages", ButtonKind::Secondary, true)
                                .shadow(theme::shadow(2))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.thread_scroll.scroll_to_bottom();
                                    cx.notify();
                                })),
                        )
                    })),
            )
            .child(dock)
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

    /// L'en-tête : sur-titre, titre (renommable), statut et chiffres, menu « … ».
    #[allow(clippy::too_many_arguments)]
    fn thread_header(&mut self, intent: &Intent, stats: Stats, archived: bool, working: bool, stacked: bool, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let id = intent.id;
        let title = intent.title();
        let closed = intent.status.is_closed();
        let can_revert = stats.merged > 0 && intent.status != IntentStatus::Dropped && !archived;
        let can_drop = !closed && stats.merged == 0 && !archived;
        // Une partie est fusionnée, le reste traîne : livrer ce qui est fait.
        let can_deliver = intent.status == IntentStatus::Planned && stats.merged > 0 && stats.merged < stats.total && !archived;
        let composer = self.composer.as_ref();
        let renaming = composer.and_then(|c| c.rename.as_ref()).filter(|r| r.intent == id).map(|r| r.input.clone());
        let menu_open = composer.is_some_and(|c| c.menu);
        let confirm_drop = composer.is_some_and(|c| c.confirm_drop == Some(id));

        let number = id.to_string().trim_start_matches("I-").to_owned();
        let crumb = div()
            .flex()
            .items_center()
            .gap(u(sp::S4))
            .text_size(u(text::XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_tertiary())
            .child(
                div()
                    .id("thread-id")
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text_secondary()))
                    .tooltip(ui::tooltip(format!("Copier {id}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(id.to_string()));
                        this.notify_success("Identifiant copié", &id.to_string(), cx);
                    }))
                    .child(format!("Intention n° {number}")),
            )
            .child(div().text_color(theme::text_disabled()).child("·"))
            .child(
                div()
                    .id("thread-opened")
                    .tooltip(ui::tooltip(ui::capitalize(&zyvro_core::text::format_moment(intent.created_at, now, local_offset_minutes()))))
                    .child(format!("ouverte {}", at_time(intent.created_at, now))),
            );

        let full_text = {
            let t = intent.text.trim();
            if t.chars().count() > 400 { t.chars().take(399).collect::<String>() + "…" } else { t.to_owned() }
        };
        let title_el = match renaming {
            Some(input) => div()
                .mt(u(sp::S3))
                .key_context("Composer")
                .on_action(cx.listener(|this, _: &act::Close, w, cx| this.cancel_rename(w, cx)))
                .child(
                    div()
                        .px(u(sp::S4))
                        .rounded(u(radius::LG))
                        .bg(theme::bg_raised())
                        .border_1()
                        .border_color(Tone::Accent.border())
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(u(text::DISPLAY))
                        .line_height(relative(1.15))
                        .child(Input::new(&input)),
                )
                .into_any_element(),
            None => {
                let current = title.clone();
                div()
                    .id("thread-title")
                    .mt(u(sp::S3))
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .min_w_0()
                    .group(ui::HOVER)
                    .when(!archived, |t| t.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| this.start_rename(id, current.clone(), w, cx))))
                    .tooltip(ui::tooltip(full_text))
                    .child(ui::display(title.clone(), text::DISPLAY).min_w_0().truncate())
                    .when(!archived, |t| t.child(ui::icon_hover(IconName::Edit, 14., theme::transparent(), theme::text_tertiary())))
                    .into_any_element()
            }
        };

        let mut meta: Vec<AnyElement> = vec![ui::state_pill(ui::capitalize(intent.status.label()), intent_tone(intent.status, working), PillLead::Dot).into_any_element()];
        if archived {
            meta.push(ui::state_pill("Archivée", None, PillLead::None).into_any_element());
        }
        if let Some(chip) = self.milestone_chip(intent, archived, cx) {
            meta.push(chip);
        }
        if let Some(chip) = self.budget_chip(intent, archived, cx) {
            meta.push(chip);
        }
        // Le travail part vers le dépôt distant, puis sa CI : où en est-on, et le lien.
        if self.agents.publishing().contains(&id) {
            meta.push(ui::state_pill("Publication et CI en cours", Some(Tone::Running), PillLead::Dot).into_any_element());
        } else if let Some(p) = self.read(|s| s.publications.get(&id).cloned()) {
            let (label, tone) = match (&p.error, p.ci.verdict) {
                (Some(_), _) => ("Push refusé".to_owned(), Some(Tone::Danger)),
                (None, zyvro_core::remote::CiVerdict::Passed) => ("CI réussie".to_owned(), Some(Tone::Success)),
                (None, zyvro_core::remote::CiVerdict::Failed) => ("CI en échec".to_owned(), Some(Tone::Danger)),
                (None, _) => (format!("Poussée sur {}/{}", p.remote, p.branch), None),
            };
            let tip = p.error.clone().unwrap_or_else(|| p.ci.summary());
            let url = p.ci.runs.iter().find(|r| !r.passed()).or(p.ci.runs.first()).map(|r| r.url.clone()).filter(|u| !u.is_empty());
            let pill = div().id("thread-ci").child(ui::state_pill(label, tone, PillLead::Dot)).tooltip(ui::tooltip(match &url {
                Some(_) => format!("{tip} · clic : ouvrir la CI"),
                None => tip,
            }));
            meta.push(match url {
                Some(url) => pill.cursor_pointer().on_click(move |_, _, cx| cx.open_url(&url)).into_any_element(),
                None => pill.into_any_element(),
            });
        }
        let mut facts: Vec<String> = Vec::new();
        if stats.total > 0 {
            facts.push(if stats.proposed { format!("{} {}", ui::plural(stats.total, "tâche"), ui::plural_word(stats.total, "proposée")) } else { stats.merged_text() });
        }
        if stats.tokens > 0 {
            facts.push(format!("{} jetons", zyvro_core::cost::format_tokens(stats.tokens)));
        }
        // Une durée sans fausse précision : « depuis 14 min », pas « 14 min 42 ».
        let duration = zyvro_core::text::format_duration(stats.duration);
        facts.push(if stats.finished { format!("en {duration}") } else { format!("depuis {duration}") });
        for (n, f) in facts.into_iter().enumerate() {
            if n > 0 {
                meta.push(ui::meta_dot().into_any_element());
            }
            meta.push(div().flex_none().font_features(theme::tabular()).child(f).into_any_element());
        }
        let meta_row = div().flex().flex_wrap().items_center().gap(u(sp::S6)).mt(u(sp::S5)).text_size(u(text::SM)).text_color(theme::text_tertiary()).children(meta);

        let menu = menu_open.then(|| {
            div().absolute().top(u(ICON_BOX + sp::S2)).right_0().child(deferred(
                anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(sp::S4)).child(
                    ui::menu(
                        [
                            Some(
                                ui::menu_item("thread-menu-rename", IconName::Edit, "Renommer", false)
                                    // Après la fermeture du menu : sinon le champ du titre perd aussitôt le clavier.
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.close_menu(cx);
                                        cx.defer_in(w, |this, w, cx| this.rename_current(w, cx));
                                    }))
                                    .into_any_element(),
                            ),
                            Some(
                                ui::menu_item("thread-menu-find", IconName::Search, "Rechercher dans le fil", false)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.close_menu(cx);
                                        this.open_find(w, cx);
                                    }))
                                    .into_any_element(),
                            ),
                            can_deliver.then(|| {
                                ui::menu_item("thread-menu-deliver", IconName::Check, "Livrer ce qui est fait", false)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_menu(cx);
                                        this.agents.deliver_done(id);
                                        this.notify_success(
                                            "Livraison de ce qui est fait",
                                            "Les tâches pas encore abouties sont laissées ; la livraison arrive dans le fil quand ce qui est fusionné est vérifié.",
                                            cx,
                                        );
                                    }))
                                    .into_any_element()
                            }),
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

        let more = (!archived).then(|| {
            div()
                .relative()
                .flex_none()
                .child(
                    ui::icon_button_sized("thread-menu-button", IconName::More, "Plus d’actions", ICON_BOX, 16.)
                        .rounded(u(radius::MD))
                        .bg(theme::bg_raised())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(cx))),
                )
                .children(menu)
        });

        let top = div()
            .flex()
            .items_start()
            .gap(u(sp::S7))
            .min_w_0()
            .child(div().flex().flex_col().flex_1().min_w_0().child(crumb).child(title_el).child(meta_row))
            .children(more);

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

        // Pas de filet sous l'en-tête : l'espace sépare.
        div()
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S5))
                    .w_full()
                    .max_w(u(size::READING + 2. * GUTTER))
                    .mx_auto()
                    .px(u(GUTTER))
                    .pt(u(sp::S9 + sp::S1))
                    .pb(u(sp::S7))
                    .child(top)
                    .children(confirm_revert)
                    .children(confirm_drop),
            )
            .into_any_element()
    }

    /// La barre de recherche du fil, sous l'en-tête.
    fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.composer.as_ref()?.find.as_ref()?;
        let has_query = !f.input.read(cx).value().trim().is_empty();
        let n = f.targets.len();
        let count = if !has_query {
            String::new()
        } else if n == 0 {
            "Aucun résultat".to_owned()
        } else {
            format!("{} sur {n}", f.current + 1)
        };
        let arrow = |id: &'static str, glyph: &'static str, hint: &'static str, keys: &'static [&'static str], delta: isize, cx: &mut Context<Self>| {
            ui::glyph_button(id, glyph, size::CONTROL_SM)
                .tooltip(ui::tooltip_keys(hint, keys))
                .on_click(cx.listener(move |this, _, _, cx| this.step_find(delta, cx)))
        };
        Some(
            div()
                .flex_none()
                .w_full()
                .max_w(u(size::READING + 2. * GUTTER))
                .mx_auto()
                .px(u(GUTTER))
                .pb(u(sp::S5))
                .child(
                    div()
                        .key_context("ThreadFind")
                        .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_find(w, cx)))
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .h(u(size::CONTROL))
                        .pl(u(sp::S6))
                        .pr(u(sp::S2))
                        .rounded(u(radius::LG))
                        .bg(theme::bg_raised())
                        .border_1()
                        .border_color(if f.focused { Tone::Accent.border() } else { theme::transparent() })
                        .shadow(theme::shadow(1))
                        .child(ui::icon(IconName::Search, 14., theme::text_tertiary()))
                        .child(div().flex_1().min_w_0().text_size(u(text::BASE)).child(Input::new(&f.input)))
                        .child(
                            div()
                                .flex_none()
                                .text_size(u(text::XS))
                                .font_features(theme::tabular())
                                .text_color(if has_query && n == 0 { Tone::Danger.text() } else { theme::text_tertiary() })
                                .child(count),
                        )
                        .child(arrow("find-prev", "‹", "Occurrence précédente", &["Maj", "Entrée"], -1, cx))
                        .child(arrow("find-next", "›", "Occurrence suivante", &["Entrée"], 1, cx))
                        .child(ui::icon_button("find-close", IconName::Close, "Fermer la recherche (Échap)").on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx)))),
                )
                .into_any_element(),
        )
    }

    /// L'accueil d'une nouvelle intention : la question, le champ, des exemples, les dernières.
    pub(crate) fn render_new_intent(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ms();
        let working: HashSet<String> = self.agents.agents().iter().map(|a| a.target.clone()).collect();
        let recent: Vec<(IntentId, String, IntentStatus, u64, bool)> = self.engine.read(|s| {
            let mut all: Vec<&Intent> = s.intents.values().collect();
            all.sort_by_key(|i| std::cmp::Reverse(i.created_at));
            all.into_iter()
                .take(4)
                .map(|i| {
                    let busy = working.contains(&i.id.to_string()) || i.tasks.iter().any(|t| working.contains(&t.to_string()));
                    (i.id, i.title(), i.status, i.created_at, busy)
                })
                .collect()
        });
        let examples: [(IconName, &str, &str); 4] = [
            (IconName::Flask, "Ajoute des tests…", "Ajoute des tests à "),
            (IconName::Alert, "Corrige le bug…", "Corrige le bug où "),
            (IconName::Sparkle, "Ajoute une option…", "Ajoute la possibilité de "),
            (IconName::Question, "Explique-moi…", "Explique-moi comment "),
        ];
        let field = self.composer_bar(true, &[], cx);

        let content = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(u(WELCOME_WIDTH))
            .child(ui::label("Nouvelle intention").text_color(Tone::Accent.solid()))
            .child(ui::display("Que veux-tu obtenir ?", text::DISPLAY).mt(u(sp::S5)))
            .child(
                div()
                    .mt(u(sp::S5))
                    .text_size(u(text::BASE))
                    .line_height(relative(leading::RELAXED))
                    .text_color(theme::text_secondary())
                    .child("Décris le résultat en langage courant. Le manager te propose un plan, les sessions le réalisent, tu valides la livraison."),
            )
            .child(div().mt(u(sp::S9)).child(field))
            .child(div().mt(u(sp::S6)).flex().flex_wrap().gap(u(sp::S3)).children(examples.into_iter().enumerate().map(|(i, (icon, label, fill))| {
                div()
                    .id(("example", i))
                    .flex()
                    .items_center()
                    .gap(u(sp::S3))
                    .h(u(size::CONTROL_SM + 2.))
                    .px(u(sp::S5))
                    .rounded_full()
                    .bg(theme::bg_raised())
                    .text_size(u(text::SM))
                    .text_color(theme::text_secondary())
                    .cursor_pointer()
                    .group(ui::HOVER)
                    .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                    .active(|s| s.bg(theme::bg_active()))
                    .on_click(cx.listener(move |this, _, w, cx| this.prefill(fill, w, cx)))
                    .child(ui::icon_hover(icon, 14., theme::text_tertiary(), Tone::Accent.text()))
                    .child(label)
            })))
            .when(!recent.is_empty(), |c| {
                c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .mt(u(sp::S11))
                        .child(div().px(u(sp::S4)).pb(u(sp::S3)).child(ui::label("Intentions récentes")))
                        .children(recent.into_iter().map(|(intent, title, status, at, busy)| {
                            let lead = if busy && !status.is_closed() { ui::Lead::Running } else { ui::Lead::Dot(intent_tone(status, false)) };
                            ui::list_row(SharedString::from(format!("recent-{intent}")), lead, title, false)
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(u(text::XS))
                                        .text_color(theme::text_tertiary())
                                        .child(format!("{} · {}", ui::capitalize(status.label()), ui::ago(at, now))),
                                )
                                .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
                        })),
                )
            });

        div()
            .id("new-intent")
            .size_full()
            .bg(theme::bg_app())
            .overflow_y_scroll()
            .child(div().min_h_full().flex().flex_col().items_center().justify_center().px(u(GUTTER)).py(u(sp::S11)).child(content))
            .into_any_element()
    }

    /// Le champ : grand, arrondi ; `@` mentionne une tâche, le trombone joint un
    /// fichier, « Envoyer » part sur Entrée. `large` : l'accueil (le champ est le sujet de la page).
    fn composer_bar(&self, large: bool, tasks: &[(TaskId, String)], cx: &mut Context<Self>) -> AnyElement {
        let Some(composer) = &self.composer else { return div().into_any_element() };
        let Some(input) = composer.input() else { return div().into_any_element() };
        let empty = input.read(cx).value().trim().is_empty();

        let glyph_button = |id: &'static str, path: &'static str, hint: &'static str| {
            ui::icon_button_frame(id, hint)
                .size(u(ICON_BOX))
                .rounded(u(radius::MD))
                .child(svg().path(path).size(u(17.)).flex_none().text_color(theme::text_tertiary()).group_hover(ui::HOVER, |s| s.text_color(theme::text_primary())))
        };
        let mention = (!large).then(|| {
            let menu = composer.mention.then(|| {
                let items: Vec<AnyElement> = if tasks.is_empty() {
                    vec![div().px(u(sp::S4)).py(u(sp::S3)).text_size(u(text::SM)).text_color(theme::text_tertiary()).child("Pas encore de tâche dans ce fil").into_any_element()]
                } else {
                    tasks
                        .iter()
                        .map(|(task, title)| {
                            let tag = task.to_string();
                            ui::menu_item(SharedString::from(format!("mention-{task}")), IconName::Layers, format!("{task}  {title}"), false)
                                .on_click(cx.listener(move |this, _, w, cx| this.insert_in_composer(&format!("{tag} "), w, cx)))
                                .into_any_element()
                        })
                        .collect()
                };
                div().absolute().top(u(-sp::S2)).right_0().child(deferred(
                    anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(sp::S4)).child(
                        ui::menu(items)
                            .id("mention-menu")
                            .occlude()
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                if let Some(c) = this.composer.as_mut() {
                                    c.mention = false;
                                }
                                cx.notify();
                            })),
                    ),
                ))
            });
            div()
                .relative()
                .flex_none()
                .child(glyph_button("composer-mention", GLYPH_AT, "Mentionner une tâche").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(c) = this.composer.as_mut() {
                        c.mention = !c.mention;
                    }
                    cx.notify();
                })))
                .children(menu)
        });
        let attach = glyph_button("composer-attach", GLYPH_CLIP, "Joindre un fichier").on_click(cx.listener(|this, _, _, cx| this.attach_files(cx)));
        let label = if large { "Envoyer au manager" } else { "Envoyer" };
        let send = div()
            .id("composer-send")
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S4))
            .h(u(SEND_H))
            .pl(u(sp::S6))
            .pr(u(sp::S4))
            .ml(u(sp::S2))
            .rounded(u(radius::LG - 1.))
            .bg(theme::bg_hover())
            .shadow(theme::shadow(1))
            .text_size(u(text::CONTROL))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_primary())
            .whitespace_nowrap()
            .child(ui::icon(IconName::Send, 15., Tone::Accent.solid()))
            .child(label)
            .child(ui::kbd_in_button("Entrée", false))
            .tooltip(ui::tooltip_keys("Envoyer · Maj+Entrée pour aller à la ligne", &["Entrée"]))
            .when(empty, |b| b.opacity(0.5).cursor_default())
            .when(!empty, |b| {
                b.cursor_pointer().hover(|s| s.bg(theme::bg_active())).active(|s| s.bg(theme::bg_selected())).on_click(cx.listener(|this, _, w, cx| this.send(w, cx)))
            });
        let tools = div().flex().flex_none().items_center().gap(u(sp::S1)).children(mention).child(attach).child(send);
        let field = div().flex_1().min_w_0().py(u(sp::S2)).text_size(u(text::BASE)).line_height(relative(leading::NORMAL)).child(Textarea::new(input));

        let frame = div()
            .id("composer")
            .key_context("Composer")
            // Un fichier déposé ici se joint au message (ailleurs, un dossier s'ouvre comme projet).
            .drag_over::<gpui_kit::ExternalPaths>(|s, _, _, _| s.border_color(Tone::Accent.border()))
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, w, cx| this.drop_on_composer(paths, w, cx)))
            .on_action(cx.listener(|this, _: &act::Close, w, cx| this.composer_escape(w, cx)))
            // ↑ et Ctrl+F sont d'abord des touches du champ : le fil les intercepte avant lui.
            .capture_action(cx.listener(|this, _: &MoveUp, w, cx| this.recall_last(w, cx)))
            .capture_action(cx.listener(|this, _: &Search, w, cx| {
                cx.stop_propagation();
                this.open_find(w, cx);
            }))
            .bg(theme::bg_raised())
            .rounded(u(CARD_RADIUS))
            .border_1()
            .border_color(if composer.field_focused { Tone::Accent.border() } else { theme::transparent() })
            .shadow(theme::shadow(2))
            .cursor_text()
            .on_click(cx.listener(|this, _, w, cx| this.focus_composer(w, cx)))
            .map(|f| {
                if large {
                    f.flex().flex_col().gap(u(sp::S4)).pl(u(sp::S7)).pr(u(sp::S4)).pt(u(sp::S6)).pb(u(sp::S4)).child(field).child(div().flex().justify_end().child(tools))
                } else {
                    f.flex().items_end().gap(u(sp::S3)).pl(u(sp::S7)).pr(u(sp::S4)).py(u(sp::S4)).child(field).child(tools)
                }
            });
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S3))
            .child(frame)
            .into_any_element()
    }

    /// Un message : toi (médaillon, bulle, heure) ou le manager (sa marque, son
    /// texte en pleine largeur), ou ce que la feuille de route ouvre (`roadmap`,
    /// avec son détail). « Copier » apparaît au survol.
    #[allow(clippy::too_many_arguments)]
    fn message_row(&self, intent: IntentId, m: &Message, roadmap: Option<&'static str>, initials: &str, opts: markdown::Options, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let human = m.from == Actor::Human && roadmap.is_none();
        let key = (intent, m.at);
        let copy_key = SharedString::from(format!("msg-{intent}-{}", m.at));
        let group = copy_key.clone();
        let long = markdown::estimated_lines(&m.text, CHARS_PER_LINE) > LONG_MESSAGE_LINES;
        // Une occurrence cherchée ne reste pas cachée dans un message replié.
        let expanded = opts.query.is_some() || self.composer.as_ref().is_some_and(|c| c.expanded.contains(&key));
        let body = div()
            .when(long && !expanded, |b| b.max_h(u(FOLDED_LINES * text::BASE * leading::RELAXED)).overflow_hidden())
            .child(markdown::render_with(format!("msg-{intent}-{}", m.at), &markdown::parse(&m.text), &opts));
        let fold = long.then(|| {
            div()
                .id(SharedString::from(format!("fold-{intent}-{}", m.at)))
                .flex()
                .items_center()
                .gap(u(sp::S2))
                .mt(u(sp::S3))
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
        let copy = {
            let shown = ui::just_copied(&copy_key);
            div().flex_none().when(!shown, |d| d.invisible()).group_hover(group.clone(), |s| s.visible()).child(ui::copy_button(copy_key.clone(), m.text.clone()))
        };
        // Citer : le message revient dans le champ, en citation, pour y répondre.
        let quote = {
            let text = markdown::plain_text(&m.text);
            div().flex_none().invisible().group_hover(group.clone(), |s| s.visible()).child(
                ui::icon_button(SharedString::from(format!("quote-{intent}-{}", m.at)), IconName::Message, "Citer dans ta réponse").on_click(cx.listener(
                    move |this, _, w, cx| {
                        let cited: String = text.chars().take(QUOTE_MAX).collect();
                        let cited = cited.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n");
                        this.insert_in_composer(&format!("{cited}\n\n"), w, cx);
                    },
                )),
            )
        };
        let when = div()
            .id(SharedString::from(format!("at-{intent}-{}", m.at)))
            .flex_none()
            .text_size(u(text::XS))
            .font_features(theme::tabular())
            .text_color(theme::text_disabled())
            .tooltip(ui::tooltip(ui::capitalize(&zyvro_core::text::format_moment(m.at, now, local_offset_minutes()))))
            .child(stamp(m.at, now));
        // L'en-tête commun : la marque, le nom, un détail ; l'heure et « Copier » à droite.
        let head = |mark: AnyElement, name: &'static str, detail: Option<&'static str>| {
            div()
                                .flex()
                                .items_center()
                                .gap(u(AUTHOR_GAP))
                .h(u(sp::S8))
                .min_w_0()
                .child(mark)
                .child(div()
                        .flex_none()
                        .text_size(u(text::BASE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.))
                        .text_color(theme::text_primary()).child(name),
                )
                .when_some(detail, |d, t| d.child(div().text_size(u(text::XS)).line_height(relative(1.)).text_color(theme::text_tertiary()).child(t)))
                .child(div().flex_1())
                .child(quote)
                .child(copy)
                .child(when)
        };
        let body =
            div().pl(u(AUTHOR + AUTHOR_GAP)).max_w(u(78. * 7.5)).text_size(u(text::BASE))
                                .line_height(relative(leading::RELAXED)).child(body).children(fold);
        if let Some(detail) = roadmap {
            // La feuille de route : le drapeau des jalons, son contrat sans cadre.
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .px(u(MSG_PAD))
                .group(group)
                .child(head(ui::tile(IconName::Flag, AUTHOR, 12., Some(Tone::Accent)).into_any_element(), "Feuille de route", Some(detail)))
                .child(body.text_color(theme::text_primary()))
                .into_any_element()
        } else if human {
            // Toi : ton message est encadré (`.ui-msg--human`).
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .pt(u(sp::S5))
                .pb(u(sp::S6))
                .px(u(sp::S6))
                .rounded(u(radius::LG))
                .bg(theme::bg_raised())
                .border_1()
                .border_color(theme::border_subtle())
                .group(group)
                .child(head(ui::avatar_initials(initials, AUTHOR).text_size(u(9.)).into_any_element(), "Toi", None))
                .child(body.text_color(theme::text_primary()))
                .into_any_element()
        } else {
            // Le manager : sa marque, son nom, son texte sans cadre.
            let provider = self.engine.read(|s| s.policy.manager);
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .px(u(MSG_PAD))
                .group(group)
                .child(head(ui::brand_mark(Identity::of(provider), AUTHOR, 12., false).into_any_element(), "Manager", Some(provider.label())))
                .child(body.text_color(theme::text_secondary()))
                .into_any_element()
        }
    }

    /// Des tâches prêtes qui ne démarrent pas : pourquoi, et quoi faire.
    /// L'outil du manager manque : ce qui manque, et deux sorties (un shell pour
    /// l'installer ou s'y connecter ; Claude comme manager si c'est Codex qui manque).
    fn missing_cli_bar(&self, provider: zyvro_core::cost::Provider, why: String, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut buttons: Vec<AnyElement> = vec![
            ui::button_icon("missing-cli-shell", IconName::Terminal, "Ouvrir un shell", ButtonKind::Primary, true)
                .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::NewShell, w, cx)))
                .into_any_element(),
        ];
        let claude_ok = self.agents.missing_cli(zyvro_core::cost::Provider::Claude).is_none();
        if provider == zyvro_core::cost::Provider::Codex && claude_ok {
            buttons.push(
                ui::button("missing-cli-claude", "Prendre Claude comme manager", ButtonKind::Secondary, None, true)
                    .on_click(cx.listener(|this, _, _, cx| match this.engine.call(&Actor::Human, tools::POLICY_SET, json!({ "manager": "claude", "reviewer": "claude" })) {
                        Ok(_) => this.notify_success("Claude tient le manager", "Et la relecture croisée. Le manager répond dans un instant ; tu peux revenir à Codex dans les Réglages.", cx),
                        Err(e) => this.notify_error("Refusé", &e.to_string(), cx),
                    }))
                    .into_any_element(),
            );
        }
        let title = format!("Le manager ne peut pas répondre : {} est introuvable", provider.label());
        banner_with_actions(ui::banner(Tone::Attention, IconName::Alert, title, Some(why.into())), buttons, stacked).into_any_element()
    }

    fn held_bar(&self, stuck: &[String], blocker: &zyvro_engine::StartBlocker, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let who = match stuck {
            [one] => format!("{one} attend : {}", blocker.short),
            many => format!("{} attendent : {}", many.join(", "), blocker.short),
        };
        let paused = self.agents.paused();
        let mut buttons: Vec<AnyElement> = Vec::new();
        if paused {
            buttons.push(
                ui::button_icon("held-resume", IconName::Play, "Reprendre les agents", ButtonKind::Primary, true)
                    .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::ToggleAgents, w, cx)))
                    .into_any_element(),
            );
        }
        if blocker.needs_cli.is_some() {
            buttons.push(
                ui::button_icon("held-shell", IconName::Terminal, "Ouvrir un shell", ButtonKind::Primary, true)
                    .on_click(cx.listener(|this, _, w, cx| this.run(zyvro_core::Action::NewShell, w, cx)))
                    .into_any_element(),
            );
        }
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
        // Suspendus : le bouton dit déjà quoi faire, l'explication longue serait de trop.
        let body = (!paused).then(|| blocker.long.clone().into());
        banner_with_actions(ui::banner(Tone::Attention, IconName::Pause, ui::capitalize(&who), body), buttons, stacked).into_any_element()
    }

    /// Les réponses à un plan : « Lancer le plan », « Ajuster » (le champ), « Abandonner ».
    fn plan_actions(&self, d: &Decision, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = d.id;
        let mut out: Vec<AnyElement> = d
            .actions
            .iter()
            .filter(|a| a.variant == Variant::Primary)
            .map(|a| {
                let answer = a.id.clone();
                ui::button_icon(SharedString::from(format!("{id}-{}", a.id)), IconName::Play, a.label.clone(), ButtonKind::Primary, false)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
                    .into_any_element()
            })
            .collect();
        out.push(
            ui::button(SharedString::from(format!("{id}-adjust")), "Ajuster", ButtonKind::Secondary, None, false)
                .tooltip(ui::tooltip("Écris au manager ce qu’il faut changer"))
                .on_click(cx.listener(|this, _, w, cx| {
                    this.thread_scroll.scroll_to_bottom();
                    let empty = this.composer.as_ref().and_then(Composer::input).is_some_and(|i| i.read(cx).value().trim().is_empty());
                    if empty {
                        this.prefill("Ajuste le plan : ", w, cx);
                    } else {
                        this.focus_composer(w, cx);
                    }
                }))
                .into_any_element(),
        );
        out.extend(d.actions.iter().filter(|a| a.variant != Variant::Primary).map(|a| {
            let answer = a.id.clone();
            let label = if a.id.starts_with("drop") { "Abandonner".to_owned() } else { a.label.clone() };
            ui::button(SharedString::from(format!("{id}-{}", a.id)), label, ButtonKind::Ghost, None, false)
                .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
                .into_any_element()
        }));
        out
    }

    /// Un plan : ses tâches en direct (un clic ouvre la revue à côté), et ses
    /// réponses tant qu'il attend d'être lancé.
    #[allow(clippy::too_many_arguments)]
    fn plan_card(
        &self,
        tasks: &[PlanRow],
        decision: Option<&Decision>,
        at: u64,
        launched: Option<u64>,
        compact: bool,
        sessions: &BTreeMap<String, AgentInfo>,
        open: Option<TaskId>,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = tasks.iter().filter(|r| !r.task.withdrawn()).count();
        let proposed = tasks.iter().all(|row| row.task.stage == Stage::Draft);
        let mut sub = match (launched, proposed) {
            (Some(l), _) => format!("lancé {}", at_time(l, now)),
            (None, true) => format!("proposé {}", at_time(at, now)),
            (None, false) => format!("lancé {}", at_time(at, now)),
        };
        if proposed && let Some(b) = plan_budget(tasks) {
            sub.push_str(&format!(" · budget {b}"));
        }
        // Ce qu'il prendra probablement de ta semaine, et s'il passe le plafond.
        let estimate = proposed.then(|| {
            let rates = self.agents.rates();
            let drafts: Vec<&Task> = tasks.iter().map(|r| &r.task).filter(|t| t.closed.is_none()).collect();
            self.engine.read(|s| zyvro_core::budget::estimate(s, &drafts, &rates))
        });
        if let Some(e) = estimate {
            sub.push_str(&format!(" · ≈ {} de ta semaine Claude", zyvro_core::quota::format_percent(e.claude)));
        }
        let over = decision.and_then(|d| d.facts.iter().find(|f| f.label == "Attention").map(|f| ui::capitalize(&f.text)));
        let tones: Vec<Option<Tone>> = tasks.iter().map(|r| task_state(r, sessions.get(&r.task.id.to_string())).1).collect();
        let segs = div().flex().flex_none().gap(u(3.)).children(tones.into_iter().map(|t| {
            div().w(u(SEG_W)).h(u(SEG_H)).rounded(u(sp::S1)).bg(t.map_or(theme::bg_active(), Tone::solid))
        }));
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme::bg_raised())
            .rounded(u(CARD_RADIUS))
            .shadow(theme::shadow(2))
            .when(decision.is_some(), |c| c.border_1().border_color(theme::turn_ring()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S5))
                    .px(u(sp::S7))
                    .pt(u(sp::S5 + 1.))
                    .pb(u(sp::S3))
                    .child(ui::icon(IconName::Layers, 16., Tone::Accent.solid()))
                    .child(div().flex_none().text_size(u(text::SM)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(format!("Plan · {}", ui::plural(n, "tâche"))))
                    .child(div().flex_1().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(sub))
                    .child(segs),
            )
            .children(tasks.iter().enumerate().map(|(i, row)| task_row(row, i > 0, sessions.get(&row.task.id.to_string()), open == Some(row.task.id), compact, now, cx)))
            .when_some(over, |c, text| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .px(u(sp::S7))
                        .py(u(sp::S4))
                        .border_t_1()
                        .border_color(theme::hairline())
                        .bg(Tone::Drift.subtle())
                        .text_size(u(text::XS))
                        .text_color(Tone::Drift.text())
                        .child(ui::icon(IconName::Gauge, 14., Tone::Drift.solid()))
                        .child(div().flex_1().min_w_0().child(text)),
                )
            })
            .when_some(decision, |c, d| {
                c.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(u(sp::S4))
                        .px(u(sp::S7))
                        .py(u(sp::S6))
                        .border_t_1()
                        .border_color(theme::hairline())
                        .children(self.plan_actions(d, cx)),
                )
            })
            .into_any_element()
    }

    /// La livraison à valider : le résultat, ce qu'elle a coûté, et la réponse.
    fn delivery_card(&self, d: &Decision, stats: Stats, bilan: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id;
        let blocks = bilan.map(markdown::parse).unwrap_or_default();
        let more = blocks.len() > DELIVERY_BLOCKS;
        let shown = &blocks[..blocks.len().min(DELIVERY_BLOCKS)];
        // Ce que les faits disent en plus des tâches : l'étape servie, savoir ajouté, tes décisions.
        let extra: Vec<(String, String)> = d
            .facts
            .iter()
            .filter(|f| matches!(f.label.as_str(), "Feuille de route" | "Savoir ajouté" | "Tes décisions" | "Plus anciennes"))
            .map(|f| (f.label.clone(), f.text.clone()))
            .collect();
        let task_titles: Vec<(String, String)> = d
            .facts
            .iter()
            .filter_map(|f| f.label.split_once(" · ").filter(|(t, _)| t.starts_with("T-")).map(|(t, title)| (t.to_owned(), title.to_owned())))
            .collect();

        // Les chiffres en grand, comme dans l'avancement.
        let stat = |value: String, label: &str| {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S2))
                .child(ui::display(value, text::XL).font_features(theme::tabular()))
                .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(label.to_owned()))
        };
        let actions = d.actions.iter().map(|a| {
            let answer = a.id.clone();
            // « Revenir sur l'intention » se dit maintenant « Annuler les fusions ».
            let label = if a.id.starts_with("revert/") { "Annuler les fusions".to_owned() } else { a.label.clone() };
            let kind = ButtonKind::from(a.variant);
            let el = if a.variant == Variant::Primary {
                // « Continuer le jalon » relance le travail ; « Valider » le clôt.
                let icon = if a.id.starts_with("continue/") { IconName::Play } else { IconName::Check };
                ui::button_icon(SharedString::from(format!("{id}-{}", a.id)), icon, label, kind, false)
            } else {
                ui::button(SharedString::from(format!("{id}-{}", a.id)), label, kind, None, false)
            };
            el.on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
        });

        div()
            .pl(u(AUTHOR_COL))
            .child(
                div()
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S7))
                    .p(u(sp::S8))
                    .bg(theme::bg_raised())
                    .rounded(u(CARD_RADIUS))
                    .border_1()
                    .border_color(Tone::Success.border())
                    .shadow(theme::shadow(2))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(u(sp::S3))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(u(sp::S3))
                                    .text_size(u(text::XS))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Tone::Success.text())
                                    .child(ui::icon(IconName::Merge, 14., Tone::Success.text()))
                                    .child("LIVRAISON · À VALIDER"),
                            )
                            .child(ui::display("Le travail est livré", text::LG))
                            .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child(if d.actions.iter().any(|a| a.id.starts_with("continue/")) {
                                // Le corps de la décision dit ce qui manque au jalon.
                                d.body.clone().unwrap_or_default()
                            } else {
                                "Valide pour clore l’intention, ou écris au manager pour une suite.".to_owned()
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(u(sp::S11))
                            .gap_y(u(sp::S5))
                            .child(stat(format!("{}/{}", stats.merged, stats.total), &format!("{} fusionnée{}", if stats.total > 1 { "tâches" } else { "tâche" }, if stats.merged > 1 { "s" } else { "" })))
                            .child(stat(ui::elapsed(stats.duration), "durée"))
                            .when(stats.tokens > 0, |r| r.child(stat(zyvro_core::cost::format_tokens(stats.tokens), "jetons"))),
                    )
                    .when(!shown.is_empty(), |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(u(sp::S4))
                                .child(ui::label("Résultat"))
                                .child(div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(markdown::render_blocks(format!("{id}-bilan"), shown)))
                                .when(more, |c| c.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child("Le bilan complet du manager est plus haut dans le fil."))),
                        )
                    })
                    .when(!task_titles.is_empty(), |c| {
                        c.child(div().flex().flex_col().gap(u(sp::S3)).children(task_titles.into_iter().map(|(task, title)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(u(sp::S5))
                                .text_size(u(text::SM))
                                .child(div().flex_none().w(u(TASK_ID_COL - sp::S4)).child(mono(task)))
                                .child(div().flex_1().min_w_0().truncate().text_color(theme::text_secondary()).child(title))
                                .child(ui::state_pill("Fusionnée", Some(Tone::Success), PillLead::Icon(IconName::Merge)))
                        })))
                    })
                    .children(extra.into_iter().map(|(label, value)| {
                        // Le jalon : son titre, puis un critère par ligne, coché (✓) ou non (✗).
                        let lines: Vec<AnyElement> = if label == "Feuille de route" {
                            value
                                .lines()
                                .enumerate()
                                .map(|(i, line)| {
                                    let (mark, text) = match line.split_once(' ') {
                                        Some(("✓", rest)) => (Some(true), rest),
                                        Some(("✗", rest)) => (Some(false), rest),
                                        _ => (None, line),
                                    };
                                    div()
                                        .flex()
                                        .items_start()
                                        .gap(u(sp::S4))
                                        .when(i == 0, |d| d.font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()))
                                        .when_some(mark, |d, met| {
                                            let (icon, color) = if met { (IconName::Check, Tone::Success.text()) } else { (IconName::Close, Tone::Danger.text()) };
                                            d.child(div().flex_none().pt(u(3.)).child(ui::icon(icon, 13., color)))
                                        })
                                        .child(div().flex_1().min_w_0().child(text.to_owned()))
                                        .into_any_element()
                                })
                                .collect()
                        } else {
                            vec![div().child(value).into_any_element()]
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(u(sp::S2))
                            .child(ui::label(if label == "Feuille de route" { "Jalon" } else { &label }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(u(sp::S2))
                                    .text_size(u(text::SM))
                                    .line_height(relative(leading::NORMAL))
                                    .text_color(theme::text_secondary())
                                    .children(lines),
                            )
                    }))
                    .child(div().flex().flex_wrap().items_center().gap(u(sp::S4)).pt(u(sp::S2)).children(actions)),
            )
            .into_any_element()
    }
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

/// Le bas d'un fil qui ne reçoit plus de message.
fn closed_note(text: &str) -> AnyElement {
    div()
        .flex_none()
        .w_full()
        .max_w(u(size::READING + 2. * GUTTER))
        .mx_auto()
        .px(u(GUTTER))
        .pt(u(sp::S4))
        .pb(u(sp::S7))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S5))
                .px(u(sp::S7))
                .py(u(sp::S6))
                .rounded(u(CARD_RADIUS))
                .bg(theme::bg_raised())
                .text_size(u(text::SM))
                .text_color(theme::text_tertiary())
                .child(ui::icon(IconName::Lock, 14., theme::text_tertiary()))
                .child(text.to_owned()),
        )
        .into_any_element()
}

/// Le manager écrit : sa marque, et ce qu'il fait en ce moment.
fn manager_working(m: &AgentInfo, now: u64, stop: Option<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(u(AUTHOR_GAP))
        .px(u(MSG_PAD))
        .child(ui::brand_mark(Identity::of(m.provider), AUTHOR, 12., false))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(sp::S2))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .h(u(sp::S8))
                        .text_size(u(text::SM))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child("Manager"))
                        .child(div().text_color(theme::text_tertiary()).child(m.choice.as_ref().map_or_else(|| format!("· {}", m.provider.label()), |c| format!("· {c}"))))
                        .child(ui::running_dot("manager-working", true))
                        .child(div().text_color(Tone::Running.text()).child("écrit sa réponse…"))
                        .child(
                            div()
                                .text_size(u(text::XS))
                                .font_features(theme::tabular())
                                .text_color(theme::text_disabled())
                                .child(format!("{} · {} jetons", ui::elapsed(now.saturating_sub(m.started_at)), zyvro_core::cost::format_tokens(m.tokens))),
                        )
                        .child(div().flex_1())
                        .children(stop),
                )
                .when_some(m.step(), |c, step| c.child(div().truncate().text_size(u(text::SM)).text_color(theme::text_tertiary()).child(live_text(&step.text)))),
        )
        .into_any_element()
}

/// Ce que fait un agent, avec le chemin qu'il touche en mono : « Édite `src/textures/mod.rs` ».
fn live_text(text: &str) -> AnyElement {
    match markdown::path_candidates(text).into_iter().next() {
        Some(r) => div()
            .flex()
            .items_baseline()
            .gap(u(sp::S2))
            .min_w_0()
            .child(div().flex_none().child(text[..r.start].trim_end().to_owned()))
            .child(div().min_w_0().truncate().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(Tone::Running.text()).child(text[r.clone()].to_owned()))
            .child(div().flex_none().child(text[r.end..].trim_start().to_owned()))
            .into_any_element(),
        None => div().min_w_0().truncate().child(text.to_owned()).into_any_element(),
    }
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
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S7))
        .py(u(sp::S5))
        .rounded(u(CARD_RADIUS))
        .bg(tone.map_or(theme::bg_raised(), Tone::subtle))
        .child(ui::icon(if reverted { IconName::Undo } else { IconName::Merge }, 16., tone.map_or(theme::text_tertiary(), Tone::solid)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(u(sp::S1))
                .child(div().text_size(u(text::SM)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).font_features(theme::tabular()).child(meta.join(" · ")))
                .when_some(r.note.clone().filter(|_| !expired || r.by != Actor::Human), |c, note| {
                    c.child(div().text_size(u(text::XS)).text_color(theme::text_secondary()).child(note))
                }),
        )
        .into_any_element()
}

/// Les demandes de permission traitées, repliées en une ligne.
fn noise_line(noise: &[&Decision], open: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let by_you = noise.iter().filter(|d| d.resolution.as_ref().is_some_and(|r| r.by == Actor::Human)).count();
    let n = noise.len();
    let what = format!("{} {}", ui::plural(n, "permission"), ui::plural_word(n, "réglée"));
    let who = if by_you == n {
        format!("{what} par toi")
    } else if by_you == 0 {
        format!("{what} par Atlas Editor")
    } else {
        format!("{what} · {by_you} par toi")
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
                .child(who)
                .child(div().text_color(Tone::Accent.text()).child(if open { "Replier" } else { "Voir" })),
        ))
        .into_any_element()
}

/// L'état d'une tâche, en une pastille : mot, teinte, repère.
fn task_state(row: &PlanRow, session: Option<&AgentInfo>) -> (String, Option<Tone>, PillLead) {
    let (task, flag) = (&row.task, row.flag);
    let after = |ids: &[TaskId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    match (task.stage, flag) {
        _ if task.withdrawn() => ("Retirée".to_owned(), None, PillLead::Icon(IconName::Close)),
        _ if task.closed.is_some() => ("Close".to_owned(), None, PillLead::Icon(IconName::Check)),
        (Stage::Merged, _) if row.dropped => ("Fusion annulée".to_owned(), None, PillLead::Icon(IconName::Undo)),
        _ if row.dropped => ("Abandonnée".to_owned(), None, PillLead::None),
        (_, Some(Flag::Failed)) => ("En échec".to_owned(), Some(Tone::Danger), PillLead::Icon(IconName::Alert)),
        (_, Some(Flag::Waiting)) => ("T’attend".to_owned(), Some(Tone::Attention), PillLead::Dot),
        (_, Some(Flag::Interrupted)) => ("Interrompue".to_owned(), Some(Tone::Drift), PillLead::Icon(IconName::Pause)),
        (Stage::Draft, _) => ("Proposée".to_owned(), None, PillLead::None),
        (Stage::Ready, Some(Flag::Blocked)) => (format!("Après {}", after(&task.depends_on)), None, PillLead::Icon(IconName::Clock)),
        (Stage::Ready, _) => match &row.waits_for {
            Some((other, _)) => (format!("Après {other}"), None, PillLead::Icon(IconName::Clock)),
            None if row.held => ("En pause".to_owned(), Some(Tone::Attention), PillLead::Icon(IconName::Pause)),
            None => ("Prête".to_owned(), Some(Tone::Accent), PillLead::Dot),
        },
        (Stage::Running, _) => ("En cours".to_owned(), Some(Tone::Running), PillLead::Dot),
        (Stage::Verifying, _) => ("Vérifications".to_owned(), Some(Tone::Running), PillLead::Dot),
        (Stage::Review, _) => match session {
            Some(s) if s.kind == AgentKind::Reviewer => (format!("Relecture · {}", s.provider.label()), Some(Tone::Review), PillLead::Icon(IconName::Eye)),
            _ if row.checks_queued => ("Vérifs en file".to_owned(), None, PillLead::Icon(IconName::Clock)),
            _ if [GateKind::Build, GateKind::Tests, GateKind::Format].iter().any(|g| task.gates.get(*g) == GateState::Running) => {
                ("Vérifications".to_owned(), Some(Tone::Running), PillLead::Dot)
            }
            _ => ("Relecture".to_owned(), Some(Tone::Review), PillLead::Icon(IconName::Eye)),
        },
        (Stage::Approved, _) if task.gates.get(GateKind::Merge) == GateState::Running => ("Fusion en cours".to_owned(), Some(Tone::Review), PillLead::Icon(IconName::Merge)),
        (Stage::Approved, _) => ("À fusionner".to_owned(), Some(Tone::Review), PillLead::Icon(IconName::Clock)),
        (Stage::Merged, _) => ("Fusionnée".to_owned(), Some(Tone::Success), PillLead::Icon(IconName::Merge)),
    }
}

/// Une tâche d'un plan : identifiant, titre, état ; dessous, ce qui s'y passe en direct.
/// Le modèle et l'effort de la session d'une tâche, discrets ; pourquoi, au survol.
fn choice_tag(task: &Task, choice: &zyvro_core::models::Choice) -> Stateful<Div> {
    let mut tip = vec![format!("Session : {}", choice.label())];
    if let Some(why) = &task.choice_why {
        tip.push(why.clone());
    } else if task.model.is_none() && task.effort.is_none() {
        tip.push("par défaut : le plan n’a rien précisé".to_owned());
    }
    tip.extend(choice.adjustments());
    tip.push("Se change dans la revue de la tâche".to_owned());
    div()
        .id(SharedString::from(format!("choice-{}", task.id)))
        .flex_none()
        .text_size(u(text::XS))
        .text_color(if choice.raised > 0 || choice.capped { Tone::Attention.text() } else { theme::text_tertiary() })
        .child(choice.short())
        .tooltip(ui::tooltip(tip.join("
")))
}

fn task_row(row: &PlanRow, rule: bool, session: Option<&AgentInfo>, selected: bool, compact: bool, now: u64, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let task = &row.task;
    let (state, tone, lead) = task_state(row, session);
    let after = |ids: &[TaskId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    // La ligne vivante : l'agent qui y travaille et ce qu'il fait.
    let live: Option<AnyElement> = match session {
        Some(s) if matches!(task.stage, Stage::Running | Stage::Verifying | Stage::Review) => {
            let (who, mark, color) = if s.kind == AgentKind::Reviewer {
                (format!("Relecture {}", s.provider.label()), Identity::of(s.provider), Tone::Review)
            } else {
                ("Session Claude".to_owned(), Identity::Claude, Tone::Running)
            };
            let doing = s.step().map(|st| st.text.clone()).unwrap_or_else(|| "démarre…".to_owned());
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S4))
                    .min_w_0()
                    .child(ui::brand_mark(mark, sp::S8, 13., false))
                    .child(div().flex_none().child(who))
                    .child(div().flex_none().text_color(theme::text_disabled()).child("—"))
                    .child(ui::pulse(SharedString::from(format!("live-{}", task.id)), div().flex_none().size(u(6.)).rounded_full().bg(color.solid())))
                    .child(div().flex_1().min_w_0().child(live_text(&doing)))
                    .child(div().flex_none().text_color(theme::text_disabled()).font_features(theme::tabular()).child(ui::elapsed(now.saturating_sub(s.started_at))))
                    .into_any_element(),
            )
        }
        _ if compact => None,
        _ => {
            let text = match (task.stage, &row.waits_for) {
                (Stage::Draft, _) => {
                    let mut parts = vec![task.lane.format(task.budget)];
                    if !task.depends_on.is_empty() {
                        parts.push(format!("après {}", after(&task.depends_on)));
                    }
                    if !task.touches.is_empty() {
                        parts.push(format!("touche {}", task.touches.join(", ")));
                    }
                    Some(parts.join(" · "))
                }
                (Stage::Ready, Some((other, path))) => Some(format!("{other} modifie aussi {path} : elle partira après sa fusion, pour éviter un conflit")),
                (Stage::Merged, _) => None,
                _ if task.closed.is_some() => task.closed.clone(),
                _ if row.flag == Some(Flag::Failed) => task.summary.clone().or_else(|| task.activity.clone()),
                _ => task.activity.clone(),
            };
            text.map(|t| div().min_w_0().truncate().child(t).into_any_element())
        }
    };
    let id = task.id;
    let merged = task.done();
    div()
        .id(SharedString::from(format!("task-{id}")))
        .flex()
        .flex_col()
        .px(u(sp::S7))
        .py(u(sp::S4))
        .cursor_pointer()
        .when(rule, |r| r.border_t_1().border_color(theme::hairline()))
        .when(selected, |r| r.bg(theme::bg_selected()))
        .when(!selected, |r| r.hover(|s| s.bg(theme::bg_hover())))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip("Ouvrir la revue de la tâche"))
        .on_click(cx.listener(move |this, _, w, cx| this.go_review(id, w, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_none().w(u(TASK_ID_COL - sp::S4)).font_family(theme::font_mono()).text_size(u(text::XS)).font_weight(FontWeight::MEDIUM).text_color(theme::text_tertiary()).child(id.to_string()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(u(text::CONTROL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if merged { theme::text_secondary() } else { theme::text_primary() })
                        .child(task.title.clone()),
                )
                .child(choice_tag(task, &row.choice))
                .child(ui::state_pill(state, tone, lead))
                // Proposée : tu peux la retirer du plan avant de le lancer.
                .when(task.stage == Stage::Draft && task.closed.is_none() && !row.dropped, |r| {
                    r.child(ui::icon_button(SharedString::from(format!("unplan-{id}")), IconName::Close, "Retirer du plan").on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.remove_from_plan(id, cx);
                    })))
                }),
        )
        .when_some(live, |r, live| r.child(div().pl(u(TASK_ID_COL)).mt(u(sp::S3)).text_size(u(text::XS)).text_color(theme::text_tertiary()).child(live)))
}
