//! La fenêtre d'Atlas Editor : état de la coque, exécution des actions, mise en page.
//!
//! L'interface n'est qu'une passerelle : elle lit l'état du moteur et agit par
//! les mêmes outils que les agents, en tant qu'humain.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Context, DragMoveEvent, Entity, ExternalPaths, FocusHandle, KeyDownEvent, ModifiersChangedEvent, Pixels, Point, ScrollHandle,
    Subscription, Window, WindowBounds, div, point, px, relative,
};
use serde_json::json;
use zyvro_core::command::{self, Command};
use zyvro_core::decision::DecisionKind;
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::model::{Activity, Human, Project, Usage};
use zyvro_core::tools;
use zyvro_core::{Action, Actor, Destination, IconName, ShellSnapshot, Zoom};
use zyvro_engine::engine::now_ms;
use zyvro_engine::{Engine, McpServer, Orchestrator, git_branch};

use crate::actions::{self as act, go};
use crate::palette::{Palette, PaletteEvent, PaletteIntent};
use crate::review::Review;
use crate::thread::Composer;
use crate::theme::{self, FONT_SANS, REM_PX, Tone, leading, text, u};
use crate::ui;

/// Message éphémère en bas à droite.
pub struct Toast {
    pub id: u64,
    pub tone: ToastTone,
    pub title: String,
    pub text: String,
    /// Un bouton dans le toast : aller voir, rendre ce qui vient d'être effacé.
    pub(crate) action: Option<ToastAction>,
}

/// Ce que fait le bouton d'un toast.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ToastAction {
    /// Ouvre une vue du projet à l'écran (libellé, vue).
    Open(&'static str, View),
    /// Rouvre un projet qu'on vient de fermer.
    Reopen(PathBuf),
}

impl ToastAction {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            ToastAction::Open(label, _) => label,
            ToastAction::Reopen(_) => "Rouvrir",
        }
    }
}

/// Toasts visibles en même temps, au plus : le plus ancien laisse sa place.
const TOASTS_MAX: usize = 3;

/// Le ton d'un toast : une teinte, une icône.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastTone {
    Info,
    Success,
    Error,
}

impl ToastTone {
    pub(crate) fn tone(self) -> Tone {
        match self {
            ToastTone::Info => Tone::Accent,
            ToastTone::Success => Tone::Success,
            ToastTone::Error => Tone::Danger,
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            ToastTone::Info => IconName::Info,
            ToastTone::Success => IconName::Check,
            ToastTone::Error => IconName::Alert,
        }
    }

    /// Le ton d'un message dont l'écran n'a pas dit le ton : un refus, un
    /// échec se lisent dans le titre.
    fn guess(title: &str) -> Self {
        let t = zyvro_core::text::fold(title);
        let error = ["refus", "illisible", "impossible", "echec", "ne s'ouvre pas", "trop de", "reste ferme"];
        if error.iter().any(|w| t.contains(w)) { ToastTone::Error } else { ToastTone::Info }
    }

    /// Combien de temps il reste : une erreur reste jusqu'à ce que tu la fermes
    /// (on la relit, on la copie), un toast avec un bouton laisse le temps de s'en servir.
    fn lifetime(self, action: bool) -> Option<Duration> {
        match self {
            ToastTone::Error => None,
            _ if action => Some(Duration::from_secs(15)),
            _ => Some(Duration::from_secs(6)),
        }
    }
}

/// Les bords qu'on peut tirer pour changer la largeur d'un panneau.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Sidebar,
    Progress,
    Review,
    /// Le haut du panneau des shells.
    Shells,
}

/// Ce qu'on tire pendant un redimensionnement.
pub(crate) struct PanelDrag(pub(crate) Edge);

/// Rien ne suit le pointeur pendant un redimensionnement.
pub(crate) struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Largeurs des panneaux (px à 100 %) : par défaut et bornes.
pub(crate) mod widths {
    pub const SIDEBAR: f32 = 264.0;
    pub const SIDEBAR_MIN: f32 = 220.0;
    pub const SIDEBAR_MAX: f32 = 380.0;
    pub const PROGRESS: f32 = 400.0;
    pub const PROGRESS_MIN: f32 = 320.0;
    pub const PROGRESS_MAX: f32 = 640.0;
    pub const REVIEW_MIN: f32 = 420.0;
    /// Ce qui reste au moins au fil à côté d'un panneau.
    pub const THREAD_MIN: f32 = 420.0;
    /// La hauteur du panneau des shells.
    pub const SHELLS: f32 = 300.0;
    pub const SHELLS_MIN: f32 = 120.0;
    /// Ce qui reste au moins au-dessus des shells.
    pub const ABOVE_SHELLS: f32 = 200.0;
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

/// Sur quoi porte un menu contextuel (clic droit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuTarget {
    /// Une intention de la barre latérale.
    Intent(IntentId),
    /// Un onglet de projet (son rang).
    Project(usize),
}

/// Un menu contextuel ouvert : sur quoi, et où (coordonnées de la fenêtre).
pub(crate) struct ContextMenu {
    pub(crate) target: MenuTarget,
    pub(crate) at: Point<Pixels>,
}

/// Ce que montre la zone principale : le fil d'une intention, une nouvelle
/// intention à écrire, ou un espace (Maintenant, Mémoire, Coûts, Réglages).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Intent(IntentId),
    NewIntent,
    Screen(Destination),
}

impl View {
    /// Le nom de la vue sur le disque : « I-3 », « new », « screen:Costs ».
    pub(crate) fn key(&self) -> Option<String> {
        match self {
            View::Intent(id) => Some(id.to_string()),
            View::NewIntent => Some("new".to_owned()),
            View::Screen(d) => Some(format!("screen:{d:?}")),
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<View> {
        if key == "new" {
            return Some(View::NewIntent);
        }
        if let Some(name) = key.strip_prefix("screen:") {
            return Destination::ALL.into_iter().find(|d| format!("{d:?}") == name).map(View::Screen);
        }
        key.parse::<IntentId>().ok().map(View::Intent)
    }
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
    /// Les messages éphémères, du plus ancien au plus récent.
    pub(crate) toasts: Vec<Toast>,
    pub(crate) commands: Vec<Command>,
    palette: Option<(Entity<Palette>, Subscription)>,
    /// Le champ pour écrire au manager, dans le fil ou pour une nouvelle intention.
    pub(crate) composer: Option<Composer>,
    pub(crate) thread_scroll: ScrollHandle,
    /// Les barres de défilement de la coque : barre latérale, écrans. La revue
    /// et l'avancement défilent eux-mêmes.
    pub(crate) sidebar_scroll: ScrollHandle,
    pub(crate) main_scroll: ScrollHandle,
    /// Largeurs tirées à la main (px à 100 %) ; la revue suit la fenêtre tant qu'on n'y touche pas.
    pub(crate) sidebar_w: f32,
    pub(crate) progress_w: f32,
    pub(crate) review_w: Option<f32>,
    /// Le bord qu'on tire en ce moment.
    pub(crate) resizing: Option<Edge>,
    /// Les intentions terminées sont toutes dépliées dans la barre latérale.
    pub(crate) show_all_done: bool,
    /// La fermeture de ce projet (son dossier) attend ta confirmation : des agents y travaillent.
    pub(crate) confirm_close: Option<PathBuf>,
    /// Un projet en cours d'ouverture, hors du thread de l'interface : son dossier et son nom.
    pub(crate) opening: Option<(PathBuf, String)>,
    /// Le fil affiché et son nombre d'éléments : un de plus, on descend le voir.
    pub(crate) thread_seen: Option<(View, usize)>,
    /// Les demandes de permission traitées sont dépliées dans le fil.
    pub(crate) show_noise: bool,
    /// La revue d'une tâche, ouverte par-dessus le fil.
    pub(crate) review: Option<Review>,
    /// Le formulaire des vérifications, tant que les Réglages sont ouverts.
    pub(crate) checks_form: Option<crate::checks_form::ChecksForm>,
    /// L'onglet ouvert des Réglages, gardé d'une visite à l'autre.
    pub(crate) settings_tab: crate::screens::SettingsTab,
    /// L'écran Savoir : recherche, ajout, correction, retrait.
    pub(crate) knowledge_view: Option<crate::knowledge_view::KnowledgeView>,
    /// L'écran Feuille de route : son éditeur et ce qui est déplié.
    pub(crate) roadmap_view: Option<crate::roadmap_view::RoadmapView>,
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
    /// Atlas Editor vient de se ramener au premier plan : Windows simule pour cela
    /// un Alt, qui ne doit pas ouvrir le menu.
    raised_at: Option<std::time::Instant>,
    me: Human,
    /// Le menu contextuel ouvert (clic droit sur une intention ou un onglet).
    pub(crate) context_menu: Option<ContextMenu>,
    /// Le renommage d'une intention, dans sa ligne de la barre latérale.
    pub(crate) sidebar_rename: Option<crate::sidebar::SidebarRename>,
    /// L'abandon de cette intention attend ta confirmation.
    pub(crate) confirm_abandon: Option<IntentId>,
    /// Une réponse sans retour (abandon, annulation des fusions) attend ta confirmation.
    pub(crate) confirm_answer: Option<PendingAnswer>,
    /// Quitter arrêterait des agents au travail : on demande.
    pub(crate) confirm_quit: bool,
    /// La dernière réponse donnée : la touche suivante, trop vite, ne répond pas à la décision d'après.
    pub(crate) answered_at: Option<std::time::Instant>,
    /// Le menu de la cloche (ce qui t'attend, partout) est ouvert.
    pub(crate) bell_open: bool,
    /// La place de la fenêtre change : seul le dernier changement est retenu.
    window_seq: u64,
    window_watch: Option<Subscription>,
    /// Les shells de tous les projets ouverts ; le panneau montre ceux du projet affiché.
    pub(crate) shells: Entity<crate::terminal::Shells>,
    pub(crate) shells_open: bool,
    /// Hauteur du panneau des shells (px à 100 %).
    pub(crate) shells_h: f32,
    /// Un shell a le clavier : les lettres lui reviennent.
    shell_focused: bool,
    /// La dernière fois que tu as eu chaque projet sous les yeux (ms Unix).
    seen: std::collections::BTreeMap<PathBuf, u64>,
    /// Quand `seen` a été écrit sur le disque pour la dernière fois.
    seen_saved_at: u64,
    /// Tu reviens : ce qui s'est passé dans ce projet pendant ton absence, montré en tête de « Maintenant ».
    pub(crate) away: Option<Away>,
    /// Les brouillons des projets qui ne sont pas à l'écran (celui à l'écran les a dans son champ).
    pub(crate) drafts: HashMap<PathBuf, HashMap<View, String>>,
    /// Le dernier enregistrement des brouillons demandé : seul lui s'écrit.
    pub(crate) drafts_seq: u64,
    /// Les notes de revue commencées, par tâche, pour les retrouver en rouvrant la revue.
    pub(crate) review_notes: HashMap<TaskId, String>,
    /// La précision qui accompagnera la réponse à une question.
    pub(crate) nuance: Option<Nuance>,
    /// Les vues quittées (Alt ←), et celles d'où l'on est revenu (Alt →), dans ce projet.
    nav_back: Vec<View>,
    nav_fwd: Vec<View>,
    /// Un retour en arrière en cours : la vue quittée ne s'empile pas.
    navigating: bool,
    /// Le filtre des intentions de la barre latérale, ouvert.
    pub(crate) sidebar_filter: Option<crate::sidebar::SidebarFilter>,
    /// Réponses du manager déjà vues, par intention du projet à l'écran.
    pub(crate) seen_replies: HashMap<IntentId, usize>,
    /// Le titre de la fenêtre (barre des tâches, Alt Tab) : changé seulement s'il diffère.
    window_title: String,
    /// La fenêtre des raccourcis clavier (« ? ») est ouverte.
    pub(crate) shortcuts_open: bool,
    /// Le dernier réglage enregistré : « Enregistré » s'affiche un instant.
    pub(crate) settings_saved_at: Option<std::time::Instant>,
}

/// Vues retenues pour « Revenir », au plus.
const NAV_MAX: usize = 50;

/// Une précision en cours d'écriture pour une question.
pub(crate) struct Nuance {
    pub(crate) decision: DecisionId,
    pub(crate) input: Entity<gpui_kit::base::input::InputState>,
    pub(crate) focused: bool,
    _subscription: Subscription,
}

/// Une réponse à confirmer avant de l'envoyer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingAnswer {
    pub(crate) decision: DecisionId,
    pub(crate) answer: String,
    pub(crate) task: Option<TaskId>,
}

/// Après une réponse, les touches de décision se taisent ce temps-là : un
/// double appui ne répond pas à la décision qui prend la place.
const ANSWER_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(350);

/// Une absence : le projet, et de quand à quand.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Away {
    pub(crate) root: PathBuf,
    pub(crate) since: u64,
    pub(crate) until: u64,
}

/// Sans clavier ni souris depuis tant, tu n'es plus devant l'écran.
const IDLE_AWAY_MS: u64 = 5 * 60_000;
/// `seen` va sur le disque au plus une fois par minute.
const SEEN_SAVE_MS: u64 = 60_000;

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
        let saved = crate::projects::remembered().widths;
        let root = engine.root().to_path_buf();
        let shells = cx.new(|cx| crate::terminal::Shells::new(root, cx));
        // Le dernier shell fermé : la fenêtre se redessine et replie le panneau.
        cx.subscribe(&shells, |_, _, _: &crate::terminal::ShellsEmptied, cx| cx.notify()).detach();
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
            toasts: Vec::new(),
            commands: command::registry(),
            palette: None,
            composer: None,
            thread_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            main_scroll: ScrollHandle::new(),
            sidebar_w: saved.sidebar.unwrap_or(widths::SIDEBAR).clamp(widths::SIDEBAR_MIN, widths::SIDEBAR_MAX),
            progress_w: saved.progress.unwrap_or(widths::PROGRESS).clamp(widths::PROGRESS_MIN, widths::PROGRESS_MAX),
            review_w: saved.review.map(|w| w.max(widths::REVIEW_MIN)),
            resizing: None,
            show_all_done: false,
            confirm_close: None,
            opening: None,
            thread_seen: None,
            show_noise: false,
            review: None,
            checks_form: None,
            settings_tab: Default::default(),
            knowledge_view: None,
            roadmap_view: None,
            toast_seq: 0,
            window_active: true,
            attention: HashMap::new(),
            last_notified: None,
            confirm_revert: None,
            archived: None,
            alt_armed: false,
            raised_at: None,
            me,
            context_menu: None,
            sidebar_rename: None,
            confirm_abandon: None,
            confirm_answer: None,
            confirm_quit: false,
            answered_at: None,
            bell_open: false,
            window_seq: 0,
            window_watch: None,
            shells,
            shells_open: false,
            shells_h: widths::SHELLS,
            shell_focused: false,
            seen: crate::projects::remembered().seen,
            seen_saved_at: 0,
            away: None,
            drafts: crate::projects::drafts_at_launch(&crate::projects::remembered()),
            drafts_seq: 0,
            review_notes: HashMap::new(),
            nuance: None,
            nav_back: Vec::new(),
            nav_fwd: Vec::new(),
            navigating: false,
            sidebar_filter: None,
            seen_replies: HashMap::new(),
            window_title: String::new(),
            shortcuts_open: false,
            settings_saved_at: None,
        };
        ws.snapshot = ws.build_snapshot();
        // Tes préférences de la dernière fois, et la vue que montrait ce projet.
        let saved = crate::projects::remembered();
        ws.dnd = saved.prefs.dnd;
        ws.zoom = saved.prefs.zoom.map(Zoom::from_percent).unwrap_or_default();
        ws.shells_h = saved.prefs.shells_h.unwrap_or(widths::SHELLS).max(widths::SHELLS_MIN);
        ws.settings_tab = saved.prefs.settings_tab.as_deref().and_then(crate::screens::SettingsTab::from_name).unwrap_or_default();
        crate::ui::set_reduce_motion(saved.prefs.reduce_motion);
        ws.view = ws.remembered_view().unwrap_or_else(|| ws.default_view());
        ws
    }

    /// À l'ouverture : ce qui t'attend, sinon ce qui avance, sinon une nouvelle intention.
    /// La vue que montrait ce projet la dernière fois, si elle a encore un sens.
    fn remembered_view(&self) -> Option<View> {
        let root = self.engine.root().to_path_buf();
        let view = crate::projects::remembered().last_view.get(&root).and_then(|k| View::from_key(k))?;
        match view {
            View::Intent(id) => self.engine.read(|s| s.intents.contains_key(&id)).then_some(view),
            other => Some(other),
        }
    }

    /// Le zoom retenu, appliqué à la fenêtre (au lancement).
    pub(crate) fn apply_zoom(&mut self, window: &mut Window) {
        let zoom = self.zoom;
        self.set_zoom(zoom, window);
    }

    /// Alt ← : la vue d'avant ; Alt → : celle qu'on vient de quitter en revenant.
    pub(crate) fn navigate_history(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if back { (&mut self.nav_back, &mut self.nav_fwd) } else { (&mut self.nav_fwd, &mut self.nav_back) };
        let Some(view) = from.pop() else { return };
        to.push(self.view);
        self.navigating = true;
        self.close_overlays(window, cx);
        self.set_view(view, window, cx);
        self.navigating = false;
    }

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
        self.stash_review_note(cx);
        self.review = None;
        if view != self.view {
            // Un autre écran s'ouvre en haut, pas là où le précédent était descendu.
            self.main_scroll.set_offset(point(px(0.), px(0.)));
        }
        if view != self.view && !self.navigating {
            self.nav_back.retain(|v| *v != self.view);
            self.nav_back.push(self.view);
            if self.nav_back.len() > NAV_MAX {
                self.nav_back.remove(0);
            }
            self.nav_fwd.clear();
        }
        if view != self.view
            && let Some(key) = view.key()
        {
            let root = self.engine.root().to_path_buf();
            crate::projects::change(|d| {
                d.last_view.insert(root, key);
            });
        }
        self.view = view;
        match view {
            View::Intent(id) => self.load_archived(id, cx),
            _ => self.archived = None,
        }
        // Les écrans gardent ce qu'on y a laissé (recherche, onglet, formulaire en cours)
        // jusqu'au changement de projet ; leurs champs, eux, ne gardent pas le clavier.
        // Les vérifications sont relues depuis le moteur, sauf si tu les modifiais.
        if view == View::Screen(Destination::Settings) {
            self.open_checks_form(window, cx);
        } else if self.checks_form.is_some() {
            if self.checks_form_dirty(cx) {
                self.set_focused(None);
            } else {
                self.checks_form = None;
            }
        }
        if view == View::Screen(Destination::Knowledge) {
            self.open_knowledge_view(window, cx);
        } else if let Some(v) = self.knowledge_view.as_mut() {
            v.focused = None;
        }
        if view == View::Screen(Destination::Roadmap) {
            self.open_roadmap_view();
        } else if let Some(v) = self.roadmap_view.as_mut() {
            v.focused = None;
        }
        self.ensure_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn select_intent(&mut self, id: IntentId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlays(window, cx);
        self.set_view(View::Intent(id), window, cx);
    }

    /// Va à ce qui t'attend : le premier fil qui a une décision ouverte, sinon « Maintenant ».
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
    /// ou un autre projet à l'écran). Une décision qu'Atlas Editor tranche seul dans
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
            (0, 0) => format!("Atlas Editor · {}", self.engine.name()),
            (0, n) => format!("Atlas Editor · {} · {n} agent{} au travail", self.engine.name(), if n > 1 { "s" } else { "" }),
            (1, _) => format!("Atlas Editor · {place} · une décision t’attend"),
            (n, _) => format!("Atlas Editor · {place} · {n} décisions t’attendent"),
        };
        crate::tray::set_status(&tooltip, waiting_total > 0);
        crate::tray::set_menu_state(waiting_total as u32, self.dnd, self.agents.paused());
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
                            Some((root.clone(), View::Intent(*id), format!("{prefix}Le manager a répondu · {}", intent.title()), crate::markdown::plain_text(&said.text)))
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
            (format!("Atlas Editor · {} choses t’attendent", items.len()), list.join(" · "))
        };
        self.last_notified = Some((first.0, first.1));
        if cfg!(debug_assertions) {
            println!("notification  {title} — {text}");
        }
        crate::tray::notify(&title, &text);
        crate::tray::flash();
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
        // Ce qui était écrit dans ce projet l'attend, pour son retour.
        if let Some(composer) = self.composer.take() {
            self.drafts.insert(self.engine.root().to_path_buf(), composer.drafts_now(cx));
        }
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
        self.review_notes.clear();
        self.archived = None;
        self.confirm_revert = None;
        self.thread_seen = None;
        self.composer = None;
        self.knowledge_view = None;
        self.roadmap_view = None;
        self.checks_form = None;
        self.show_all_done = false;
        self.sidebar_rename = None;
        self.confirm_abandon = None;
        self.confirm_answer = None;
        self.nuance = None;
        self.nav_back.clear();
        self.nav_fwd.clear();
        self.sidebar_filter = None;
        self.seen_replies.clear();
        let root = self.engine.root().to_path_buf();
        self.shells.update(cx, |s, _| s.show_project(&root));
        let view = view.or_else(|| self.remembered_view()).unwrap_or_else(|| self.default_view());
        // La vue de l'autre projet ne s'empile pas dans l'historique de celui-ci.
        self.navigating = true;
        self.set_view(view, window, cx);
        self.navigating = false;
        crate::projects::remember(&self.slots, self.active_project);
        self.refresh(cx);
    }

    /// Les projets fermés récemment qui existent encore et ne sont pas ouverts.
    pub(crate) fn recent_projects(&self) -> Vec<PathBuf> {
        crate::projects::remembered()
            .recent
            .into_iter()
            .filter(|p| p.join(".zyvro").exists() || p.join(".git").exists())
            .filter(|p| !self.slots.iter().any(|s| crate::projects::same(&s.root, p)))
            .collect()
    }

    /// Rouvre un projet récent (`None` : le dernier fermé).
    pub(crate) fn reopen_recent(&mut self, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match root.or_else(|| self.recent_projects().into_iter().next()) {
            Some(root) => self.add_project(root, window, cx),
            None => self.notify("Aucun projet récent", "Les projets que tu fermes apparaissent ici, pour les rouvrir d’un geste.", cx),
        }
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

    /// Ouvre un projet de plus (ou montre celui qui l'est déjà). Le journal se
    /// relit hors du thread de l'interface : un onglet « Ouverture… » en tient la place.
    pub(crate) fn add_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Rouvert : il quitte la liste des récents.
        let reopened = root.clone();
        crate::projects::change(|d| d.recent.retain(|p| !crate::projects::same(p, &reopened)));
        if let Some(i) = self.slots.iter().position(|s| crate::projects::same(&s.root, &root)) {
            self.switch_project(i, window, cx);
            return;
        }
        if self.opening.is_some() {
            self.notify("Un projet s’ouvre déjà", "Attends qu’il soit prêt pour en ouvrir un autre.", cx);
            return;
        }
        if self.slots.len() >= crate::projects::MAX_OPEN {
            self.notify_error("Trop de projets ouverts", &format!("Ferme un onglet d’abord : {} projets au plus.", crate::projects::MAX_OPEN), cx);
            return;
        }
        let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
        self.opening = Some((root.clone(), name));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let opened = cx.background_executor().spawn(async move { crate::projects::open(&root) }).await;
            this.update_in(cx, |ws, window, cx| ws.opened(opened, window, cx)).ok();
        })
        .detach();
    }

    /// Le projet demandé est ouvert (ou refusé) : il prend son onglet et passe à l'écran.
    fn opened(&mut self, opened: Result<crate::projects::Opened, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        match opened {
            Ok(opened) => {
                let root = opened.engine.root().to_path_buf();
                // Ouvert entre-temps par un autre chemin : on garde le premier.
                if let Some(i) = self.slots.iter().position(|s| crate::projects::same(&s.root, &root)) {
                    opened.agents.stop_all();
                    self.switch_project(i, window, cx);
                    return;
                }
                Self::listen(&opened.engine, cx);
                let name = opened.engine.name();
                self.slots.push(crate::projects::Slot { root, name: name.clone(), held: Some(opened) });
                self.switch_project(self.slots.len() - 1, window, cx);
                self.notify_success(&format!("{name} ouvert"), "Ses agents continuent même quand un autre projet est à l’écran.", cx);
            }
            Err(e) => self.notify_error("Ce dossier ne s’ouvre pas comme projet", &e, cx),
        }
        cx.notify();
    }

    /// Combien d'agents travaillent dans ce projet ouvert.
    pub(crate) fn agents_in(&self, index: usize) -> usize {
        if index == self.active_project {
            return self.agents.agents().len();
        }
        self.slots.get(index).and_then(|s| s.held.as_ref()).map_or(0, |o| o.agents.agents().len())
    }

    /// Demande à fermer l'onglet d'un projet : si des agents y travaillent, il
    /// faut le confirmer.
    pub(crate) fn request_close_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.slots.len() < 2 || index >= self.slots.len() {
            return;
        }
        if self.agents_in(index) > 0 {
            self.close_overlays(window, cx);
            self.confirm_close = Some(self.slots[index].root.clone());
            // Le clavier revient à la fenêtre : Échap et Entrée vont au dialogue, pas à un champ.
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            self.close_project(index, window, cx);
        }
    }

    /// La fermeture confirmée : le projet retenu, s'il est toujours ouvert.
    pub(crate) fn confirm_close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.confirm_close.take() else { return };
        if let Some(i) = self.slots.iter().position(|s| s.root == root) {
            self.close_project(i, window, cx);
        }
        cx.notify();
    }

    /// Montre l'onglet suivant (`delta` = 1) ou précédent (-1), en boucle.
    fn cycle_project(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.slots.len();
        if n < 2 {
            return;
        }
        let next = (self.active_project as isize + delta).rem_euclid(n as isize) as usize;
        self.close_overlays(window, cx);
        self.switch_project(next, window, cx);
    }

    /// Ctrl 1 … 8 : le n-ième onglet (compté à partir de 0 ici).
    fn show_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.slots.len() {
            self.close_overlays(window, cx);
            self.switch_project(index, window, cx);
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
        self.shells.update(cx, |s, cx| s.forget_project(&slot.root, cx));
        if let Some(opened) = slot.held {
            opened.agents.stop_all();
            self.attention.remove(&slot.root);
            drop(opened);
        }
        crate::projects::remember(&self.slots, self.active_project);
        let closed = slot.root.clone();
        crate::projects::change(|d| {
            d.recent.retain(|p| !crate::projects::same(p, &closed));
            d.recent.insert(0, closed);
            d.recent.truncate(crate::projects::RECENT_MAX);
        });
        let action = ToastAction::Reopen(slot.root.clone());
        self.push_toast_with(ToastTone::Info, &format!("{} fermé", slot.name), "Son journal garde tout ; Ctrl Maj T le rouvre.", Some(action), cx);
        self.refresh(cx);
    }

    /// « Ajouter une précision » sous une question : un champ, qui prend le clavier.
    pub(crate) fn open_nuance(&mut self, decision: DecisionId, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::base::input::{InputEvent, InputState};
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Ta précision : une contrainte, une nuance, ce qui compte pour toi"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if let Some(n) = this.nuance.as_mut() {
                match event {
                    InputEvent::Focus => n.focused = true,
                    InputEvent::Blur => n.focused = false,
                    _ => {}
                }
            }
            cx.notify();
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.nuance = Some(Nuance { decision, input, focused: true, _subscription: subscription });
        cx.notify();
    }

    /// Une réponse choisie à une question, avec la précision écrite dessous s'il y en a une.
    pub(crate) fn answer_choice(&mut self, decision: DecisionId, answer: &str, cx: &mut Context<Self>) {
        let note = self.nuance.as_ref().filter(|n| n.decision == decision).map(|n| n.input.read(cx).value().trim().to_owned()).filter(|t| !t.is_empty());
        match note {
            Some(note) => {
                self.answered_at = Some(std::time::Instant::now());
                self.resolve_with_note(decision, answer, Some(note), cx);
            }
            None => self.resolve(decision, answer, cx),
        }
        if self.nuance.as_ref().is_some_and(|n| n.decision == decision) {
            self.nuance = None;
        }
    }

    /// Répond à une décision, en tant qu'humain.
    pub(crate) fn resolve(&mut self, decision: DecisionId, answer: &str, cx: &mut Context<Self>) {
        self.answered_at = Some(std::time::Instant::now());
        let result = self.engine.call(
            &Actor::Human,
            tools::DECISION_RESOLVE,
            json!({ "decision": decision, "answer": answer }),
        );
        match result {
            Ok(out) => {
                let label = out["label"].as_str().unwrap_or(answer).to_owned();
                let text = if out["knowledge"].is_string() {
                    format!("« {label} », ajoutée au savoir du projet.")
                } else {
                    format!("« {label} ».")
                };
                self.notify_success("Réponse enregistrée", &text, cx);
            }
            Err(e) => self.notify_error("Réponse refusée", &e.to_string(), cx),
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
                if self.shortcuts_open {
                    self.shortcuts_open = false;
                } else if self.confirm_quit {
                    self.confirm_quit = false;
                } else if self.confirm_close.is_some() {
                    self.confirm_close = None;
                } else if self.confirm_answer.is_some() {
                    self.confirm_answer = None;
                } else if self.confirm_abandon.is_some() {
                    self.confirm_abandon = None;
                } else if self.confirm_revert.is_some() {
                    self.confirm_revert = None;
                } else if self.composer.as_mut().is_some_and(|c| c.close_popup()) {
                } else if self.nuance.is_some() {
                    self.nuance = None;
                    window.focus(&self.focus, cx);
                } else if self.context_menu.is_some() {
                    self.context_menu = None;
                } else if self.bell_open {
                    self.bell_open = false;
                } else if self.menu_open {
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
                    self.notify("Agents suspendus", "Plus aucun lancement, même après un redémarrage ; ceux qui travaillent finissent leur tâche.", cx);
                } else {
                    self.notify("Agents repris", "Le manager et les sessions reprennent le travail en attente.", cx);
                }
            }
            Action::OpenProject => self.choose_project(cx),
            Action::ReopenProject => self.reopen_recent(None, window, cx),
            Action::ToggleDoNotDisturb => {
                self.dnd = !self.dnd;
                let dnd = self.dnd;
                crate::projects::change(|d| d.prefs.dnd = dnd);
            }
            Action::FilterIntents => self.open_sidebar_filter(window, cx),
            Action::CheckUpdates => {
                crate::updater::check_now();
                self.notify("Vérification des mises à jour", "Le résultat arrive dans un instant.", cx);
            }
            Action::ShowShortcuts => {
                self.shortcuts_open = !self.shortcuts_open;
                window.focus(&self.focus, cx);
            }
            Action::Back => self.navigate_history(true, window, cx),
            Action::Forward => self.navigate_history(false, window, cx),
            Action::ZoomIn => self.set_zoom(self.zoom.zoom_in(), window),
            Action::ZoomOut => self.set_zoom(self.zoom.zoom_out(), window),
            Action::ZoomReset => self.set_zoom(Zoom::default(), window),
            Action::ToggleMaximize => window.zoom_window(),
            Action::Minimize => window.minimize_window(),
            Action::NextDecision => self.next_decision(window, cx),
            Action::PrevIntent => self.step_intent(-1, window, cx),
            Action::NextIntent => self.step_intent(1, window, cx),
            Action::RenameIntent => match self.view {
                View::Intent(id) => self.rename_in_sidebar(id, window, cx),
                _ => self.notify("Aucune intention ouverte", "Ouvre le fil d’une intention pour la renommer.", cx),
            },
            Action::ToggleShells => self.toggle_shells(window, cx),
            Action::NewShell => {
                self.shells_open = true;
                let root = self.engine.root().to_path_buf();
                let label = crate::terminal::project_label(&root);
                self.shells.update(cx, |s, cx| s.open(root, label, window, cx));
            }
            Action::CopyProjectPath => {
                let root = self.engine.root().display().to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(root.clone()));
                self.notify_success("Chemin copié", &root, cx);
            }
            Action::Quit => self.quit(false, cx),
        }
        cx.notify();
    }

    fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.bell_open = false;
        self.context_menu = None;
        self.close_palette(window, cx);
    }

    /// Clic droit sur une intention ou un onglet : son menu, sous le pointeur.
    pub(crate) fn open_context_menu(&mut self, target: MenuTarget, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // Le clavier revient à la fenêtre : Échap ferme le menu, pas un champ.
        self.close_palette(window, cx);
        window.focus(&self.focus, cx);
        self.menu_open = false;
        self.bell_open = false;
        self.context_menu = Some(ContextMenu { target, at });
        cx.notify();
    }

    /// La cloche : ce qui t'attend, dans tous les projets ouverts.
    pub(crate) fn toggle_bell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        window.focus(&self.focus, cx);
        self.menu_open = false;
        self.context_menu = None;
        self.bell_open = !self.bell_open;
        cx.notify();
    }

    /// Les décisions ouvertes, tous projets confondus.
    pub(crate) fn waiting_everywhere(&self) -> u32 {
        self.snapshot.projects.iter().map(|p| p.waiting).sum()
    }

    /// Le moteur d'un projet ouvert, à l'écran ou non.
    pub(crate) fn engine_of(&self, index: usize) -> Option<Arc<Engine>> {
        if index == self.active_project {
            return Some(self.engine.clone());
        }
        self.slots.get(index).and_then(|s| s.held.as_ref()).map(|o| o.engine.clone())
    }

    /// Où t'attend une décision : chaque projet ouvert, dans l'ordre des
    /// onglets ; dans un projet, les fils dans l'ordre de la barre latérale,
    /// puis « Maintenant » pour ce qui ne relève d'aucune intention.
    fn decision_targets(&self) -> Vec<(usize, View)> {
        let mut out = Vec::new();
        for index in 0..self.slots.len() {
            let Some(engine) = self.engine_of(index) else { continue };
            engine.read(|s| {
                let (waiting, _, _) = crate::sidebar::sidebar_rows(s, None, None);
                out.extend(waiting.into_iter().map(|r| (index, View::Intent(r.id))));
                if s.open_decisions().any(|d| s.intent_of(d).is_none()) {
                    out.push((index, View::Screen(Destination::Atelier)));
                }
            });
        }
        out
    }

    /// « Ton tour » (Ctrl J) : la prochaine décision qui t'attend, après celle
    /// à l'écran ; un nouvel appui passe à la suivante, d'un projet à l'autre.
    pub(crate) fn next_decision(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.decision_targets();
        if targets.is_empty() {
            self.notify_success("Rien ne t’attend", "Aucune décision ouverte : les agents avancent seuls.", cx);
            return;
        }
        let here = (self.active_project, self.view);
        let next = match targets.iter().position(|t| *t == here) {
            Some(i) => (i + 1) % targets.len(),
            None => targets.iter().position(|t| t.0 == self.active_project).unwrap_or(0),
        };
        let (project, view) = targets[next];
        if project != self.active_project {
            self.switch_project(project, window, cx);
        }
        match view {
            View::Intent(id) => self.select_intent(id, window, cx),
            other => self.set_view(other, window, cx),
        }
    }

    /// Abandonner une intention (après confirmation) : ses tâches ne seront pas lancées.
    pub(crate) fn abandon_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        self.confirm_abandon = None;
        match self.engine.call(&Actor::Human, tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" })) {
            Ok(_) => self.notify("Intention abandonnée", "Ses tâches ne seront pas lancées. Son fil reste lisible.", cx),
            Err(e) => self.notify_error("Abandon refusé", &e.to_string(), cx),
        }
        cx.notify();
    }

    /// Des fichiers déposés sur la fenêtre : chaque dossier s'ouvre comme projet.
    fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = paths.paths().iter().filter(|p| p.is_dir()).cloned().collect();
        match dirs.first() {
            Some(root) => {
                if dirs.len() > 1 {
                    self.notify("Un dossier à la fois", "Le premier s’ouvre ; dépose les autres ensuite.", cx);
                }
                self.close_overlays(window, cx);
                self.add_project(root.clone(), window, cx);
            }
            None => self.notify("Dépose un dossier", "Un projet s’ouvre depuis son dossier. Pour joindre un fichier à un message, dépose-le sur le champ du fil.", cx),
        }
    }

    /// Retient la place de la fenêtre à chaque changement (la dernière, une
    /// demi-seconde après : un glisser n'écrit pas cent fois).
    pub(crate) fn watch_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_watch = Some(cx.observe_window_bounds(window, |this, window, cx| this.window_moved(window, cx)));
    }

    fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
        };
        let state = crate::projects::WindowState {
            x: bounds.origin.x / px(1.),
            y: bounds.origin.y / px(1.),
            w: bounds.size.width / px(1.),
            h: bounds.size.height / px(1.),
            maximized,
        };
        self.window_seq += 1;
        let seq = self.window_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            this.update(cx, |ws, _| {
                if ws.window_seq == seq {
                    crate::projects::remember_window(state);
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commands = self.commands.clone();
        // Les intentions du projet, dans l'ordre de la barre latérale.
        let intents: Vec<PaletteIntent> = self.engine.read(|s| {
            let (w, a, d) = crate::sidebar::sidebar_rows(s, None, None);
            w.into_iter()
                .chain(a)
                .chain(d)
                .map(|r| {
                    let tasks: Vec<TaskId> = s.intents.get(&r.id).map(|i| i.tasks.clone()).unwrap_or_default();
                    let task_text: Vec<String> = tasks.iter().filter_map(|t| s.tasks.get(t)).map(|t| format!("{} {}", t.id, t.title)).collect();
                    let hay = zyvro_core::text::fold(&format!("{} {} {} {}", r.id, r.title, r.full, task_text.join(" ")));
                    PaletteIntent { id: r.id, title: r.title, note: r.note, tone: r.tone, hay, tasks }
                })
                .collect()
        });
        let palette = cx.new(|cx| Palette::new(commands, intents, window, cx));
        let subscription = cx.subscribe_in(&palette, window, |this, _, event, window, cx| match event {
            PaletteEvent::Run(action) => this.run(*action, window, cx),
            PaletteEvent::OpenIntent(id) => this.select_intent(*id, window, cx),
            PaletteEvent::OpenTask(intent, task) => {
                this.select_intent(*intent, window, cx);
                this.go_review(*task, window, cx);
            }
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
        crate::projects::change(|d| d.prefs.zoom = (!zoom.is_default()).then_some(zoom.percent()));
    }

    /// Un message éphémère ; son ton se lit dans le titre (un refus est une erreur).
    pub fn notify(&mut self, title: &str, text: &str, cx: &mut Context<Self>) {
        self.push_toast(ToastTone::guess(title), title, text, cx);
    }

    /// Un message éphémère qui dit que c'est fait.
    /// Tu as ce projet sous les yeux (fenêtre au premier plan, clavier ou
    /// souris touchés il y a peu) : c'est noté. Si tu reviens après une
    /// absence et que des choses se sont passées, « Maintenant » s'ouvre avec
    /// leur résumé. Appelé chaque seconde.
    pub(crate) fn note_presence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let present = window.is_window_active() && !crate::tray::hidden() && crate::platform::idle_ms().is_none_or(|idle| idle < IDLE_AWAY_MS);
        if !present {
            return;
        }
        let now = now_ms();
        let root = self.engine.root().to_path_buf();
        if let Some(last) = self.seen.get(&root).copied()
            && now.saturating_sub(last) >= zyvro_core::report::AWAY_MS
        {
            let rates = self.agents.rates();
            let report = self.engine.read(|s| zyvro_core::report::report(s, last, now, &rates));
            if !report.is_empty() {
                // Le résumé attend en tête de « Maintenant » ; ce que tu faisais reste à l'écran.
                self.away = Some(Away { root: root.clone(), since: last, until: now });
                if self.view == View::Screen(Destination::Atelier) {
                    cx.notify();
                } else {
                    let action = ToastAction::Open("Voir le résumé", View::Screen(Destination::Atelier));
                    self.push_toast_with(ToastTone::Info, "Pendant ton absence", &report.headline(), Some(action), cx);
                }
            }
        }
        self.seen.insert(root, now);
        if now.saturating_sub(self.seen_saved_at) >= SEEN_SAVE_MS {
            self.seen_saved_at = now;
            crate::projects::remember_seen(&self.seen);
        }
    }

    /// « Vu » : le résumé de l'absence se referme.
    pub(crate) fn dismiss_away(&mut self, cx: &mut Context<Self>) {
        self.away = None;
        cx.notify();
    }

    /// Arrête les agents de tous les projets et quitte.
    /// Quitter : les agents s'arrêtent avec Atlas Editor. S'il en travaille et
    /// que rien ne l'a encore confirmé, on demande d'abord.
    pub(crate) fn quit(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        let working: usize = (0..self.slots.len()).map(|i| self.agents_in(i)).sum();
        if !confirmed && working > 0 {
            self.confirm_quit = true;
            cx.notify();
            return;
        }
        self.confirm_quit = false;
        // Une mise à jour prête s'installe en quittant : la prochaine ouverture est à jour.
        if let Err(e) = crate::updater::apply(false) {
            eprintln!("mise à jour non installée : {e}");
        }
        self.shut_down(cx);
    }

    fn shut_down(&mut self, cx: &mut Context<Self>) {
        crate::projects::remember_seen(&self.seen);
        self.save_drafts(cx);
        self.agents.stop_all();
        for opened in self.slots.iter().filter_map(|s| s.held.as_ref()) {
            opened.agents.stop_all();
        }
        crate::tray::remove();
        crate::instance::forget();
        cx.quit();
    }

    /// Le verdict d'une vérification de mise à jour demandée à la main.
    pub(crate) fn announce_check(&mut self, verdict: &crate::updater::UpdateState, cx: &mut Context<Self>) {
        use crate::updater::UpdateState;
        match verdict {
            UpdateState::UpToDate => self.notify_success("Atlas Editor est à jour", &verdict.label(), cx),
            UpdateState::Failed(_) | UpdateState::Off(_) => self.notify_error("Vérification impossible", &verdict.label(), cx),
            _ => {}
        }
        cx.notify();
    }

    /// « Redémarrer » : installe la version prête, la lance, et quitte. Les
    /// sessions coupées reprennent leur conversation au démarrage suivant.
    pub(crate) fn restart_for_update(&mut self, cx: &mut Context<Self>) {
        match crate::updater::apply(true) {
            Ok(Some(_)) => self.shut_down(cx),
            Ok(None) => self.notify("Rien à installer", "Aucune mise à jour n’est prête.", cx),
            Err(e) => self.notify_error("La mise à jour ne s’est pas installée", &e, cx),
        }
    }

    /// Une nouvelle version est téléchargée : un toast, et une notification si
    /// la fenêtre n'est pas sous les yeux.
    pub(crate) fn announce_update(&mut self, version: &str, cx: &mut Context<Self>) {
        let text = "Elle s’installe quand tu quittes Atlas Editor ; « Redémarrer », dans la barre d’état, l’installe tout de suite.";
        self.notify_success(&format!("Atlas Editor {version} est prête"), text, cx);
        if !self.window_active {
            crate::tray::notify(&format!("Atlas Editor {version} est prête"), text);
        }
        cx.notify();
    }

    pub(crate) fn notify_success(&mut self, title: &str, text: &str, cx: &mut Context<Self>) {
        self.push_toast(ToastTone::Success, title, text, cx);
    }

    /// Un message éphémère qui dit ce qui a échoué ; il reste plus longtemps.
    pub(crate) fn notify_error(&mut self, title: &str, text: &str, cx: &mut Context<Self>) {
        self.push_toast(ToastTone::Error, title, text, cx);
    }

    fn push_toast(&mut self, tone: ToastTone, title: &str, text: &str, cx: &mut Context<Self>) {
        self.push_toast_with(tone, title, text, None, cx);
    }

    /// Un toast avec un bouton (aller voir…).
    pub(crate) fn push_toast_with(&mut self, tone: ToastTone, title: &str, text: &str, action: Option<ToastAction>, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let id = self.toast_seq;
        let lifetime = tone.lifetime(action.is_some());
        self.toasts.push(Toast { id, tone, title: title.into(), text: text.into(), action });
        // Trop de toasts : le plus ancien part, une erreur en dernier (elle attend d'être lue).
        if self.toasts.len() > TOASTS_MAX {
            let oldest = self.toasts.iter().position(|t| t.tone != ToastTone::Error).unwrap_or(0);
            self.toasts.remove(oldest);
        }
        if let Some(lifetime) = lifetime {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(lifetime).await;
                this.update(cx, |this, cx| this.close_toast(id, cx)).ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Le bouton d'un toast : il fait son action, et le toast part.
    pub(crate) fn run_toast_action(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.toasts.iter().find(|t| t.id == id).and_then(|t| t.action.clone()) else { return };
        self.close_toast(id, cx);
        match action {
            ToastAction::Open(_, View::Intent(intent)) => self.select_intent(intent, window, cx),
            ToastAction::Open(_, view) => self.set_view(view, window, cx),
            ToastAction::Reopen(root) => self.reopen_recent(Some(root), window, cx),
        }
    }

    pub(crate) fn close_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    /// Le bord tiré suit le pointeur, dans ses bornes.
    fn drag_edge(&mut self, event: &DragMoveEvent<PanelDrag>, window: &mut Window, cx: &mut Context<Self>) {
        let edge = event.drag(cx).0;
        let rem = window.rem_size();
        let x = event.event.position.x / rem * REM_PX;
        let total = window.viewport_size().width / rem * REM_PX;
        // Ce qu'il reste à droite de la barre latérale, une fois le fil servi.
        let room = total - self.sidebar_w - widths::THREAD_MIN;
        match edge {
            Edge::Sidebar => self.sidebar_w = x.clamp(widths::SIDEBAR_MIN, widths::SIDEBAR_MAX),
            Edge::Progress => {
                self.progress_w = (total - x).clamp(widths::PROGRESS_MIN, widths::PROGRESS_MAX.min(room).max(widths::PROGRESS_MIN));
            }
            Edge::Review => self.review_w = Some((total - x).clamp(widths::REVIEW_MIN, room.max(widths::REVIEW_MIN))),
            Edge::Shells => {
                let y = event.event.position.y / rem * REM_PX;
                let height = window.viewport_size().height / rem * REM_PX;
                // La barre d'état sous le panneau (environ 28 px), le reste au-dessus.
                let max = (height - widths::ABOVE_SHELLS).max(widths::SHELLS_MIN);
                self.shells_h = (height - 28. - y).clamp(widths::SHELLS_MIN, max);
            }
        }
        self.resizing = Some(edge);
        cx.notify();
    }

    /// Le glisser est fini : les largeurs sont retenues pour la prochaine fois.
    fn end_resize(&mut self) {
        if self.resizing == Some(Edge::Shells) {
            let h = self.shells_h;
            crate::projects::change(|d| d.prefs.shells_h = Some(h));
        }
        if self.resizing.take().is_some() {
            crate::projects::remember_widths(crate::projects::Widths {
                sidebar: Some(self.sidebar_w),
                progress: Some(self.progress_w),
                review: self.review_w,
            });
        }
    }

    /// Une saisie a le clavier : les lettres et les flèches lui reviennent.
    pub(crate) fn typing(&self) -> bool {
        self.sidebar_rename.is_some()
            || self.review.as_ref().is_some_and(|r| r.writing())
            || self.composer.as_ref().is_some_and(|c| c.focused)
            || self.checks_form.as_ref().is_some_and(|f| f.typing())
            || self.knowledge_view.as_ref().is_some_and(|v| v.typing())
            || self.roadmap_view.as_ref().is_some_and(|v| v.typing())
            || self.shell_focused
            || self.nuance.as_ref().is_some_and(|n| n.focused)
            || self.sidebar_filter.as_ref().is_some_and(|f| f.focused)
    }

    /// Montre les shells (un premier s'ouvre dans le dossier du projet) et leur
    /// donne le clavier ; les cache s'ils ont déjà le clavier.
    pub(crate) fn toggle_shells(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.shells.read(cx).focus.contains_focused(window, cx);
        if self.shells_open && focused {
            self.shells_open = false;
            window.focus(&self.focus, cx);
        } else {
            self.shells_open = true;
            let label = crate::terminal::project_label(self.engine.root());
            self.shells.update(cx, |s, cx| s.ensure_one(&label, window, cx));
        }
        cx.notify();
    }

    /// Un shell dans l'emplacement de travail d'une tâche (sa branche), sinon
    /// sur la branche d'Atlas Editor.
    pub(crate) fn open_task_shell(&mut self, task: zyvro_core::ids::TaskId, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.engine.root().to_path_buf();
        let held = zyvro_engine::git::slots(&root).into_iter().find(|(_, _, t)| *t == Some(task)).map(|(_, dir, _)| dir);
        let integration = zyvro_engine::git::integration_dir(&root);
        let (cwd, label) = match held {
            Some(dir) => (dir, task.to_string()),
            None if zyvro_engine::git::is_worktree(&integration) => (integration, "zyvro/integration".to_owned()),
            None => (root, crate::terminal::project_label(self.engine.root())),
        };
        self.shells_open = true;
        self.shells.update(cx, |s, cx| s.open(cwd, label, window, cx));
        cx.notify();
    }

    /// Flèches haut et bas : l'intention précédente ou suivante de la barre latérale.
    pub(crate) fn step_intent(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let show_all = self.show_all_done;
        let order: Vec<IntentId> = self.engine.read(|s| {
            let (w, a, d) = crate::sidebar::sidebar_rows(s, None, None);
            let done = if show_all { d.len() } else { d.len().min(crate::sidebar::DONE_SHOWN) };
            w.into_iter().chain(a).chain(d.into_iter().take(done)).map(|r| r.id).collect()
        });
        if order.is_empty() {
            return;
        }
        let at = match self.view {
            View::Intent(id) => order.iter().position(|i| *i == id),
            _ => None,
        };
        let next = match at {
            Some(i) => (i as isize + delta).clamp(0, order.len() as isize - 1) as usize,
            None if delta > 0 => 0,
            None => order.len() - 1,
        };
        if at != Some(next) {
            self.select_intent(order[next], window, cx);
        }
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

    /// Dans un fil (et dans « Maintenant »), les touches affichées répondent à
    /// sa première décision ouverte ; pas pendant qu'on écrit. Les flèches
    /// passent d'une intention à l'autre.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.alt_armed = false;
        let m = event.keystroke.modifiers;
        // Entrée confirme la fermeture demandée (Échap l'annule, par `Dismiss`).
        if self.confirm_close.is_some() && event.keystroke.key == "enter" {
            cx.stop_propagation();
            self.confirm_close_project(window, cx);
            return;
        }
        if let Some(id) = self.confirm_abandon
            && event.keystroke.key == "enter"
        {
            cx.stop_propagation();
            self.abandon_intent(id, cx);
            return;
        }
        if self.confirm_quit && event.keystroke.key == "enter" {
            cx.stop_propagation();
            self.quit(true, cx);
            return;
        }
        if self.confirm_answer.is_some() && event.keystroke.key == "enter" {
            cx.stop_propagation();
            self.confirm_pending_answer(window, cx);
            return;
        }
        if let Some(id) = self.confirm_revert
            && event.keystroke.key == "enter"
            && !self.typing()
        {
            cx.stop_propagation();
            self.revert_intent(id, cx);
            return;
        }
        if let Some(id) = self.composer.as_ref().and_then(|c| c.confirm_drop)
            && event.keystroke.key == "enter"
            && !self.typing()
        {
            cx.stop_propagation();
            self.drop_intent(id, cx);
            return;
        }
        if self.has_overlay() || m.control || m.alt || m.platform || self.typing() {
            return;
        }
        let key = event.keystroke.key.to_lowercase();
        if self.review.is_some() {
            if self.review_key(&key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        // « ? » : tous les raccourcis.
        if key == "?" || event.keystroke.key_char.as_deref() == Some("?") {
            cx.stop_propagation();
            self.run(Action::ShowShortcuts, window, cx);
            return;
        }
        // « / » ou Entrée : retour au champ, avec son brouillon.
        if (key == "/" || key == "enter") && matches!(self.view, View::Intent(_) | View::NewIntent) && self.composer.is_some() {
            cx.stop_propagation();
            self.focus_composer(window, cx);
            return;
        }
        // Les flèches passent d'un fil à l'autre ; sur un écran, elles le font défiler.
        if !m.shift && (key == "up" || key == "down") && matches!(self.view, View::Intent(_) | View::NewIntent) {
            cx.stop_propagation();
            self.step_intent(if key == "up" { -1 } else { 1 }, window, cx);
            return;
        }
        let scope = match self.view {
            View::Intent(id) => Some(id),
            View::Screen(Destination::Atelier) => None,
            _ => return,
        };
        // Juste après une réponse, la touche ne répond pas à la décision qui prend la place.
        if self.answered_at.is_some_and(|at| at.elapsed() < ANSWER_COOLDOWN) {
            return;
        }
        // [ et ] : la décision précédente ou suivante de la carte « Ton tour ».
        if let View::Intent(intent) = self.view
            && (key == "[" || key == "]")
        {
            cx.stop_propagation();
            self.step_turn(intent, if key == "[" { -1 } else { 1 }, cx);
            return;
        }
        // Dans un fil, les touches vont à la décision que montre la carte « Ton tour ».
        let shown = scope.and_then(|id| self.turn_decision(id));
        let hit = self.engine.read(|s| {
            let d = match shown {
                Some(d) => s.decisions.get(&d)?,
                None => s.open_decisions().find(|d| s.intent_of(d) == scope)?,
            };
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
        self.palette.is_some()
            || self.menu_open
            || self.bell_open
            || self.context_menu.is_some()
            || self.confirm_close.is_some()
            || self.confirm_abandon.is_some()
            || self.confirm_answer.is_some()
            || self.confirm_quit
            || self.shortcuts_open
            || self.confirm_revert.is_some()
            || self.composer.as_ref().is_some_and(|c| c.has_popup())
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_active = window.is_window_active();
        // Le titre de la fenêtre dit le projet et ce qui t'attend, pour la barre des tâches et Alt Tab.
        let waiting = self.snapshot.waiting;
        let title = match waiting {
            0 => format!("{} — Atlas Editor", self.engine.name()),
            1 => format!("{} · 1 t’attend — Atlas Editor", self.engine.name()),
            n => format!("{} · {n} t’attendent — Atlas Editor", self.engine.name()),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        // Le glisser d'un bord s'est fini (bouton relâché, où que ce soit).
        if self.resizing.is_some() && !cx.has_active_drag() {
            self.end_resize();
        }
        // Pendant qu'on écrit un retour, « g » puis « n » sont des lettres, pas
        // un raccourci : « page » ne doit pas ouvrir « Maintenant ».
        self.ensure_composer(window, cx);
        // Le dernier shell du projet fermé (ou un projet sans shell affiché) :
        // le panneau se replie au lieu de garder sa place vide, et le clavier
        // revient à la fenêtre.
        if self.shells_open && !self.shells.read(cx).has_content() {
            self.shells_open = false;
            if self.shells.read(cx).focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
        }
        self.shell_focused = self.shells_open && self.shells.read(cx).focus.contains_focused(window, cx);
        let typing = self.typing();
        let key_context = if self.has_overlay() || typing { "Workspace overlay" } else { act::WORKSPACE };
        let resizing = self.resizing;

        div()
            .id("workspace")
            .key_context(key_context)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &act::TogglePalette, w, cx| this.run(Action::TogglePalette, w, cx)))
            .on_action(cx.listener(|this, _: &act::ToggleAppMenu, w, cx| this.run(Action::ToggleAppMenu, w, cx)))
            .on_action(cx.listener(|this, _: &act::Dismiss, w, cx| this.run(Action::Dismiss, w, cx)))
            .on_action(cx.listener(|this, _: &act::NewIntent, w, cx| this.run(Action::NewIntent, w, cx)))
            .on_action(cx.listener(|this, _: &act::QuitApp, w, cx| this.run(Action::Quit, w, cx)))
            .on_action(cx.listener(|this, _: &act::NavBack, w, cx| this.run(Action::Back, w, cx)))
            .on_action(cx.listener(|this, _: &act::FilterIntents, w, cx| this.run(Action::FilterIntents, w, cx)))
            .on_action(cx.listener(|this, _: &act::NavForward, w, cx| this.run(Action::Forward, w, cx)))
            // Les boutons « précédent » et « suivant » de la souris.
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back), cx.listener(|this, _, w, cx| this.run(Action::Back, w, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward), cx.listener(|this, _, w, cx| this.run(Action::Forward, w, cx)))
            .on_action(cx.listener(|_, _: &act::HideApp, _, cx| cx.hide()))
            .on_action(cx.listener(|this, _: &act::OpenProject, w, cx| this.run(Action::OpenProject, w, cx)))
            .on_action(cx.listener(|this, _: &act::ReopenProject, w, cx| this.run(Action::ReopenProject, w, cx)))
            .on_action(cx.listener(|this, _: &act::ToggleDoNotDisturb, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomIn, w, cx| this.run(Action::ZoomIn, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomOut, w, cx| this.run(Action::ZoomOut, w, cx)))
            .on_action(cx.listener(|this, _: &act::ZoomReset, w, cx| this.run(Action::ZoomReset, w, cx)))
            .on_action(cx.listener(|this, _: &act::GoAtelier, w, cx| this.run(go(Destination::Atelier), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoCosts, w, cx| this.run(go(Destination::Costs), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoKnowledge, w, cx| this.run(go(Destination::Knowledge), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoRoadmap, w, cx| this.run(go(Destination::Roadmap), w, cx)))
            .on_action(cx.listener(|this, _: &act::GoSettings, w, cx| this.run(go(Destination::Settings), w, cx)))
            .on_action(cx.listener(|this, _: &act::NextProject, w, cx| this.cycle_project(1, w, cx)))
            .on_action(cx.listener(|this, _: &act::PrevProject, w, cx| this.cycle_project(-1, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project1, w, cx| this.show_project(0, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project2, w, cx| this.show_project(1, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project3, w, cx| this.show_project(2, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project4, w, cx| this.show_project(3, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project5, w, cx| this.show_project(4, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project6, w, cx| this.show_project(5, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project7, w, cx| this.show_project(6, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project8, w, cx| this.show_project(7, w, cx)))
            .on_action(cx.listener(|this, _: &act::Project9, w, cx| this.show_project(this.slots.len().saturating_sub(1), w, cx)))
            .on_action(cx.listener(|this, _: &act::NextDecision, w, cx| this.run(Action::NextDecision, w, cx)))
            .on_action(cx.listener(|this, _: &act::PrevIntent, w, cx| this.run(Action::PrevIntent, w, cx)))
            .on_action(cx.listener(|this, _: &act::NextIntent, w, cx| this.run(Action::NextIntent, w, cx)))
            .on_action(cx.listener(|this, _: &act::RenameIntent, w, cx| this.run(Action::RenameIntent, w, cx)))
            .on_action(cx.listener(|this, _: &act::CopyProjectPath, w, cx| this.run(Action::CopyProjectPath, w, cx)))
            .on_action(cx.listener(|this, _: &act::ToggleShells, w, cx| this.run(Action::ToggleShells, w, cx)))
            .on_action(cx.listener(|this, _: &act::NewShell, w, cx| this.run(Action::NewShell, w, cx)))
            .on_action(cx.listener(|this, _: &act::FindInThread, w, cx| {
                // Ctrl+F cherche là où l'on est : dans le fil, ou dans la Mémoire.
                if this.view == View::Screen(Destination::Knowledge) {
                    this.focus_search(w, cx);
                } else {
                    this.open_find(w, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(Self::on_modifiers))
            .on_key_down(cx.listener(Self::on_key_down))
            // Les bords des panneaux suivent le pointeur tant qu'on les tire.
            .on_drag_move(cx.listener(Self::drag_edge))
            .on_drop(cx.listener(|this, _: &PanelDrag, _, cx| {
                this.end_resize();
                cx.notify();
            }))
            // Un dossier déposé sur la fenêtre s'ouvre comme projet.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| this.drop_paths(paths, w, cx)))
            .when(resizing == Some(Edge::Shells), |d| d.cursor_row_resize())
            .when(resizing.is_some_and(|e| e != Edge::Shells), |d| d.cursor_col_resize())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .text_color(theme::text_primary())
            .font_family(FONT_SANS)
            .text_size(u(text::BASE))
            .line_height(relative(leading::NORMAL))
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .relative()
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
                            .flex_col()
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .child(self.render_main(window, cx))
                                    .child(self.render_toasts(cx)),
                            )
                            .when(self.shells_open, |col| {
                                col.child(
                                    div()
                                        .relative()
                                        .flex_none()
                                        .h(u(self.shells_h))
                                        .border_t_1()
                                        .border_color(theme::border_subtle())
                                        .child(self.shells.clone())
                                        .child(
                                            ui::resize_handle_h("shells-resize", resizing == Some(Edge::Shells))
                                                .top_0()
                                                .on_drag(PanelDrag(Edge::Shells), |_, _, _, cx| cx.new(|_| DragGhost)),
                                        ),
                                )
                            }),
                    )
                    // La palette s'ouvre au centre de la fenêtre, sous la recherche.
                    .when_some(self.palette.as_ref(), |body, (palette, _)| body.child(scrim("palette-scrim", cx).child(palette.clone()))),
            )
            .child(self.render_status_bar(cx))
            .when(self.menu_open, |root| root.child(self.render_app_menu(cx)))
            .when(self.bell_open, |root| root.child(self.render_bell_menu(cx)))
            .when(self.context_menu.is_some(), |root| root.child(self.render_context_menu(cx)))
            .when(self.confirm_close.is_some(), |root| root.child(self.render_confirm_close(cx)))
            .when(self.confirm_abandon.is_some(), |root| root.child(self.render_confirm_abandon(cx)))
            .when(self.confirm_answer.is_some(), |root| root.child(self.render_confirm_answer(cx)))
            .when(self.confirm_quit, |root| root.child(self.render_confirm_quit(cx)))
            .when(self.shortcuts_open, |root| root.child(self.render_shortcuts(cx)))
            .child(crate::overlays::file_drop_hint())
    }
}

impl Workspace {
    /// La zone principale : le fil (avec la revue ou l'avancement à côté,
    /// quand la place le permet), une nouvelle intention, ou un écran.
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let resizing = self.resizing;
        let review_w = self.review_w;
        let main_scroll = self.main_scroll.clone();
        match (self.review.is_some(), self.view) {
            // La revue à côté du fil, quand la fenêtre est assez large.
            (true, View::Intent(id)) if side_by_side(window) => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .child(div().flex_1().min_w(u(widths::THREAD_MIN)).min_h_0().child(self.render_thread(id, true, cx)))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .h_full()
                        .map(|d| match review_w {
                            Some(w) => d.w(u(w)),
                            None => d.w(relative(0.52)).min_w(u(480.)),
                        })
                        .bg(theme::bg_panel())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        // La revue défile elle-même (en-tête et décision épinglés) :
                        // le panneau ne lui donne qu'une hauteur définie.
                        .child(div().id("review-panel").flex_1().min_h_0().min_w_0().child(self.render_review(true, window, cx)))
                        .child(edge_handle("review-resize", Edge::Review, resizing).left_0()),
                )
                .into_any_element(),
            // L'avancement à côté du fil, toujours visible quand il y a des tâches.
            // (et avant le plan, pendant que le manager le prépare).
            (false, View::Intent(id))
                if side_by_side(window)
                    && self.read(|s| s.intents.get(&id).is_some_and(|i| !i.tasks.is_empty() || i.status == zyvro_core::work::IntentStatus::Open)) =>
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .child(div().flex_1().min_w(u(widths::THREAD_MIN)).min_h_0().child(self.render_thread(id, true, cx)))
                .child(
                    div()
                        .relative()
                        .w(u(self.progress_w))
                        .flex_none()
                        .h_full()
                        .bg(theme::bg_panel())
                            .border_l_1()
                            .border_color(theme::border_subtle())
                        .child(self.render_progress(id, cx))
                        .child(edge_handle("progress-resize", Edge::Progress, resizing).left_0()),
                )
                .into_any_element(),
            (false, View::Intent(id)) => div().flex_1().min_w_0().min_h_0().child(self.render_thread(id, false, cx)).into_any_element(),
            (false, View::NewIntent) => div().flex_1().min_w_0().min_h_0().child(self.render_new_intent(cx)).into_any_element(),
            // La revue en plein écran défile elle-même, comme dans le panneau.
            (true, _) => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(div().id("main").size_full().min_h_0().child(self.render_review(false, window, cx)))
                .into_any_element(),
            (false, View::Screen(_)) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(ui::scroll_y("main-scrollbar", &main_scroll, div().id("main").child(self.render_screen(cx))))
                .into_any_element(),
        }
    }
}

/// Assez de place pour le fil et la revue côte à côte (barre latérale, fil
/// de 420 px, revue de 480 px au moins, au zoom courant).
fn side_by_side(window: &Window) -> bool {
    window.viewport_size().width / window.rem_size() >= theme::size::SCREEN / REM_PX
}

/// La poignée d'un bord de panneau : la tirer change sa largeur.
pub(crate) fn edge_handle(id: &'static str, edge: Edge, resizing: Option<Edge>) -> gpui_kit::Stateful<gpui_kit::Div> {
    ui::resize_handle(id, resizing == Some(edge)).on_drag(PanelDrag(edge), |_, _, _, cx| cx.new(|_| DragGhost))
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
        .pt(u(theme::sp::S11))
        .px(u(theme::sp::S7))
        .on_click(cx.listener(|this, _, w, cx| this.run(Action::Dismiss, w, cx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_refus_se_lit_comme_une_erreur() {
        assert_eq!(ToastTone::guess("Réponse refusée"), ToastTone::Error);
        assert_eq!(ToastTone::guess("Journal illisible"), ToastTone::Error);
        assert_eq!(ToastTone::guess("Ce dossier ne s’ouvre pas comme projet"), ToastTone::Error);
        assert_eq!(ToastTone::guess("Agents suspendus"), ToastTone::Info);
        assert_eq!(ToastTone::guess("Réglages enregistrés"), ToastTone::Info);
    }
}
