//! L'orchestrateur : il lance les agents quand il y a du travail.
//!
//! - L'humain écrit dans le fil d'une intention → le manager (Codex CLI ou
//!   Claude Code, au choix des réglages) lit le fil, répond, et propose un
//!   plan (`zyvro_plan_commit`) que l'humain lance.
//! - Une tâche prête, dépendances satisfaites → une session Claude Code dans
//!   un worktree Git dédié (`zyvro/T-n`), qui rend compte par les outils Atlas Editor.
//!
//! Sobre en mémoire : un agent n'existe que le temps de son travail, le
//! nombre de sessions simultanées est plafonné (une session Claude Code pèse
//! plusieurs centaines de Mo), et leurs journaux vont sur disque, pas en
//! mémoire. Tout tourne sur le thread tokio du serveur MCP.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

use zyvro_core::autopilot;
use zyvro_core::budget::{self, Rates, Standing};
use zyvro_core::checks::{CheckResult, CheckRun, CheckStatus, Checks, MAX_CHECK_ROUNDS, MainCheck, Scope};
use zyvro_core::quota::{Rate, format_percent};
use zyvro_core::cost::{Provider, Run, RunOutcome, RunRole, Tokens, UsageLimit, format_tokens};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::diff::{DiffStats, parse_unified};
use zyvro_core::event::EventKind;
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::knowledge::{self as kn, KnowledgeKind, ProjectMap};
use zyvro_core::review::{AgentReview, MAX_REVIEW_ROUNDS, Verdict};
use zyvro_core::roadmap::{self as rm, Horizon, Milestone, MilestoneStatus};
use zyvro_core::models::{self, Effort, ModelTier};
use zyvro_core::policy::Policy;
use zyvro_core::remote::{CiReport, CiVerdict, Publication};
use zyvro_core::text::{format_duration, format_moment};
use crate::steps::{self, STEPS_KEPT, Step};
use zyvro_core::tools;
use zyvro_core::work::{Flag, GateKind, GateState, Intent, IntentStatus, Lane, Role, Stage, Task};
use zyvro_core::{Actor, ProjectState};

use crate::checks::{self as check_runner, CHECK_TIMEOUT};
use crate::ci;
use crate::engine::{DATA_DIR, Engine, local_offset_minutes, now_ms};
use crate::git::{self, MergeOutcome};
use crate::memory;
use crate::watchdog::{self, Finding};
use crate::mcp::{McpAccess, McpServer};

/// Réglages du lancement des agents.
#[derive(Clone, Debug)]
pub struct AgentsConfig {
    pub codex: String,
    pub claude: String,
    /// Sessions Claude Code simultanées au plus, imposées par
    /// `ZYVRO_MAX_SESSIONS` ; sinon le réglage du projet.
    pub max_sessions: Option<usize>,
    /// Modèle imposé à toutes les sessions (`ZYVRO_SESSION_MODEL`, alias Claude
    /// Code : « sonnet », « opus »…) ; sinon celui que le manager choisit par tâche.
    pub session_model: Option<String>,
    /// Modèle du manager quand c'est Claude Code qui tient le rôle.
    pub manager_model: String,
    /// Modèle du relecteur quand c'est Claude Code qui relit.
    pub reviewer_model: String,
    /// Lancer des agents ; `ZYVRO_AGENTS=off` les coupe au démarrage.
    pub enabled: bool,
    /// Relecture croisée par un agent avant l'humain ; `ZYVRO_REVIEW=off` la coupe.
    pub cross_review: bool,
    /// Une commande de vérification au plus (`ZYVRO_CHECK_TIMEOUT`, en minutes).
    pub check_timeout: std::time::Duration,
    /// Emplacements de travail gardés d'une tâche à l'autre, avec leurs builds,
    /// imposés par `ZYVRO_SLOTS` ; sinon un de plus que de sessions, pour
    /// qu'une tâche en revue n'empêche pas la suivante de partir.
    pub slots: Option<usize>,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        let env = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
        let max_sessions = env("ZYVRO_MAX_SESSIONS").and_then(|v| v.parse().ok());
        Self {
            codex: env("ZYVRO_CODEX").unwrap_or_else(|| "codex".into()),
            claude: env("ZYVRO_CLAUDE").unwrap_or_else(|| "claude".into()),
            max_sessions,
            slots: env("ZYVRO_SLOTS").and_then(|v| v.parse().ok()).filter(|n: &usize| *n > 0),
            session_model: env("ZYVRO_SESSION_MODEL"),
            manager_model: env("ZYVRO_MANAGER_MODEL").unwrap_or_else(|| "opus".into()),
            reviewer_model: env("ZYVRO_REVIEWER_MODEL").unwrap_or_else(|| "opus".into()),
            enabled: env("ZYVRO_AGENTS").is_none_or(|v| v != "off"),
            cross_review: env("ZYVRO_REVIEW").is_none_or(|v| v != "off"),
            check_timeout: env("ZYVRO_CHECK_TIMEOUT")
                .and_then(|m| m.parse::<u64>().ok())
                .filter(|m| *m > 0)
                .map_or(CHECK_TIMEOUT, |m| std::time::Duration::from_secs(m * 60)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentKind {
    Manager,
    Session,
    Reviewer,
}

/// Un agent en train de travailler, tel que l'interface le montre.
#[derive(Clone, Debug)]
pub struct AgentInfo {
    pub kind: AgentKind,
    /// Le fournisseur qui le fait tourner (Claude Code ou Codex).
    pub provider: Provider,
    /// Son modèle et son effort, en clair (« Sonnet · effort élevé »).
    pub choice: Option<String>,
    pub name: String,
    /// Intention ou tâche portée (« I-3 », « T-12 »).
    pub target: String,
    pub title: String,
    pub started_at: u64,
    /// Jetons consommés par ce lancement.
    pub tokens: u64,
    /// Ce qu'il a fait dernièrement, lu dans son flux (le plus récent en dernier).
    pub steps: Vec<Step>,
    /// Sa dernière ligne de sortie : un agent muet depuis longtemps est bloqué.
    pub last_output: u64,
}

impl AgentInfo {
    /// Ce qu'il fait en ce moment.
    pub fn step(&self) -> Option<&Step> {
        self.steps.last()
    }
}

/// Ce qui empêche toutes les tâches prêtes de démarrer, dit à l'humain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartBlocker {
    /// Quelques mots, pour la barre latérale (« Claude à 96 % »).
    pub short: String,
    /// La phrase complète, pour le fil.
    pub long: String,
    /// La pause vient du seuil des réglages : monter le seuil relance tout.
    pub below_limit: bool,
    /// Le dossier n'est pas un dépôt Git : l'initialiser relance tout.
    pub needs_git: bool,
    /// L'outil de ce fournisseur manque (pas installé, pas dans le PATH).
    pub needs_cli: Option<Provider>,
}

struct Running {
    info: AgentInfo,
    stop: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct Book {
    paused: bool,
    manager: Option<Running>,
    sessions: BTreeMap<TaskId, Running>,
    /// Fenêtres de limite pour lesquelles l'humain a été prévenu de la pause.
    quota_noticed: HashSet<String>,
    /// Tâches arrêtées (budget, échec) : pas de relance sans l'humain.
    held_tasks: HashSet<TaskId>,
    /// Décisions d'Atlas Editor dont la réponse a déjà été appliquée.
    handled: HashSet<DecisionId>,
    /// Conversation Claude Code de chaque tâche, pour reprendre plutôt que recommencer.
    conversations: BTreeMap<TaskId, String>,
    /// Sessions coupées par une fermeture d'Atlas Editor, reprises dans leur conversation.
    interrupted: HashSet<TaskId>,
    /// Relancées à la demande de l'humain : une conversation neuve, pas celle du journal.
    fresh: HashSet<TaskId>,
    /// Relectures croisées en cours.
    reviewers: BTreeMap<TaskId, Running>,
    /// Relectures qui n'ont pas pu se faire : l'humain relit sans elles (et pourquoi).
    review_skipped: BTreeMap<TaskId, String>,
    /// Tâches dont les vérifications sont lancées ou en file.
    checking: HashSet<TaskId>,
    /// Les commandes du projet ont été cherchées depuis le démarrage.
    checks_probed: bool,
    /// Une lecture des limites de Codex est en cours.
    codex_reading: bool,
    /// Pourquoi la dernière lecture des limites de Codex a échoué.
    codex_error: Option<String>,
    /// Dernière lecture réussie : une limite inchangée n'est pas rejournalisée.
    codex_read_at: Option<u64>,
    /// Où en est la branche du projet par rapport à celle d'Atlas Editor.
    follow: Option<git::Follow>,
    /// Intentions dont le retour est en cours.
    reverting: HashSet<IntentId>,
    /// Tâches fusionnées que la vérification après fusion n'a pas encore
    /// couvertes : leur intention n'est pas livrée, la branche du projet ne
    /// les suit pas.
    unchecked: HashSet<TaskId>,
    /// Le dépôt distant que suit la branche du projet, relu toutes les 30 s.
    upstream: Option<git::Upstream>,
    /// L'amont a été lu au moins une fois depuis le démarrage.
    upstream_read: bool,
    /// Intentions dont Atlas Editor pousse le travail ou attend la CI.
    publishing: HashSet<IntentId>,
    /// Intentions prévenues à 80 % de leur plafond (avec ce plafond).
    budget_warned: HashSet<(IntentId, u8)>,
    /// Intentions dont les sessions ont été arrêtées au-delà du plafond.
    budget_stopped: HashSet<(IntentId, u8)>,
    /// Ce qu'une session reprise doit savoir de son interruption.
    resume_note: BTreeMap<TaskId, &'static str>,
    /// Intentions dont tu as arrêté le manager : son tour coupé n'est pas repris seul.
    manager_halted: HashSet<IntentId>,
    /// Les outils introuvables au démarrage (Claude Code, Codex), et pourquoi.
    missing_cli: BTreeMap<Provider, String>,
    /// La tâche dont les vérifications tournent en ce moment (les autres attendent leur tour).
    checks_now: Option<TaskId>,
    /// Le réglage « agents suspendus », relu à chaque tour : `paused()` ne lit
    /// jamais le moteur (l'interface l'appelle parfois en pleine lecture du moteur).
    policy_paused: bool,
}

struct Inner {
    engine: Arc<Engine>,
    mcp: McpAccess,
    config: AgentsConfig,
    /// Le dossier est un dépôt Git (il peut le devenir pendant qu'Atlas Editor tourne).
    git: AtomicBool,
    /// Ce qui ne tourne qu'avec Git (suivi de la branche…) est lancé.
    git_upkeep: AtomicBool,
    book: Mutex<Book>,
    /// Une seule fusion à la fois dans le projet.
    merging: tokio::sync::Mutex<()>,
    /// Une seule vérification à la fois : un build ou des tests occupent la machine.
    checking: tokio::sync::Mutex<()>,
    /// Les seuils du chien de garde.
    watch: watchdog::Limits,
}

#[derive(Clone)]
pub struct Orchestrator {
    inner: Arc<Inner>,
    runtime: tokio::runtime::Handle,
}

impl Orchestrator {
    /// Démarre l'orchestrateur sur le runtime du serveur MCP.
    pub fn start(engine: Arc<Engine>, mcp: &McpServer, config: AgentsConfig) -> Self {
        let git = AtomicBool::new(engine.root().join(".git").exists());
        let policy_paused = engine.read(|s| s.policy.paused);
        let book = Book { paused: !config.enabled, policy_paused, ..Book::default() };
        let inner = Arc::new(Inner {
            engine,
            mcp: mcp.access(),
            config,
            git,
            git_upkeep: AtomicBool::new(false),
            book: Mutex::new(book),
            merging: tokio::sync::Mutex::new(()),
            checking: tokio::sync::Mutex::new(()),
            watch: watchdog::Limits::from_env(),
        });
        let runtime = mcp.runtime();
        let run = inner.clone();
        runtime.spawn(async move { run.run().await });
        // Les limites de Codex dès l'ouverture : la barre d'état et le manager en ont besoin.
        if inner.config.enabled {
            runtime.spawn(inner.clone().read_codex_limits());
        }
        Self { inner, runtime }
    }

    /// Revient sur une intention entière : ses fusions encore en vigueur sont
    /// annulées dans la branche principale, en un commit, ses agents arrêtés,
    /// et elle est abandonnée. Le résultat arrive dans son fil.
    pub fn revert_intent(&self, intent: IntentId) {
        self.runtime.spawn(self.inner.clone().revert_intent(intent));
    }

    /// Relit les limites du forfait Codex (environ une seconde, sans rien consommer).
    pub fn refresh_codex_limits(&self) {
        self.runtime.spawn(self.inner.clone().read_codex_limits());
    }

    /// Ce qui empêche les tâches prêtes de démarrer, s'il y a quelque chose
    /// qui les retient toutes (sans rien changer).
    pub fn start_blocker(&self) -> Option<StartBlocker> {
        let inner = &self.inner;
        let say = |short: &str, long: String, below_limit: bool| Some(StartBlocker { short: short.to_owned(), long, below_limit, needs_git: false, needs_cli: None });
        if !inner.git() {
            return Some(StartBlocker {
                short: "pas de dépôt Git".to_owned(),
                long: "ce dossier n’est pas un dépôt Git (il n’a pas de .git) : chaque session travaille dans sa propre copie Git du projet. Initialise Git ici, ou ouvre dans Atlas Editor le dossier où le dépôt est cloné.".to_owned(),
                below_limit: false,
                needs_git: true,
                needs_cli: None,
            });
        }
        let missing = inner.book().missing_cli.get(&Provider::Claude).cloned();
        if let Some(why) = missing {
            return Some(StartBlocker {
                short: "Claude Code introuvable".to_owned(),
                long: format!("{why} : les sessions ne peuvent pas partir. {}", crate::clis::install_hint(Provider::Claude)),
                below_limit: false,
                needs_git: false,
                needs_cli: Some(Provider::Claude),
            });
        }
        if inner.paused() {
            return say("agents suspendus", "les agents sont suspendus (« Reprendre », dans la barre d’état ou la palette).".to_owned(), false);
        }
        if inner.max_sessions() == 0 {
            return say("aucune session permise", "aucune session n’est permise (ZYVRO_MAX_SESSIONS=0).".to_owned(), false);
        }
        // Pas de quoi faire tourner une session de plus et ses compilations.
        if inner.book().sessions.is_empty()
            && let Some(mb) = memory::available_mb().filter(|mb| memory::sessions_room(Some(*mb)) == 0)
        {
            return say(
                &format!("mémoire : {} libres", memory::format_mb(mb)),
                format!(
                    "il ne reste que {} de mémoire libre, et une session demande environ {} avec ses compilations. Elles partiront quand de la mémoire se libérera (ferme ce qui n’est pas utile).",
                    memory::format_mb(mb),
                    memory::format_mb(memory::SESSION_NEEDS_MB)
                ),
                false,
            );
        }
        let now = now_ms();
        let (gate, limit, pause_at) = inner.engine.read(|s| {
            let (gate, _) = quota_gate(s, Provider::Claude, now);
            (gate, s.costs.tightest(Provider::Claude, now).cloned(), s.policy.pause_at)
        });
        if gate != QuotaGate::Hold {
            return None;
        }
        let limit = limit?;
        let reset = limit.resets_at.map_or_else(
            || "à sa réinitialisation".to_owned(),
            |r| format!("le {} (dans {})", format_moment(r, now, local_offset_minutes()), format_duration(r.saturating_sub(now))),
        );
        let below_limit = !limit.exhausted();
        let why = if below_limit {
            format!("ton réglage met les sessions en pause à {pause_at} %")
        } else {
            "sa limite est atteinte".to_owned()
        };
        say(
            &format!("Claude à {} %", limit.percent),
            format!("Claude est à {} % de sa limite ({}) : {why}. Elles reprendront {reset}.", limit.percent, limit.window_label()),
            below_limit,
        )
    }

    /// Où en est la branche courante du projet par rapport à celle d'Atlas Editor
    /// (`None` avant le premier relevé).
    pub fn main_follow(&self) -> Option<git::Follow> {
        self.inner.book().follow.clone()
    }

    /// Le dépôt distant de la branche du projet, s'il en a un.
    pub fn upstream(&self) -> Option<git::Upstream> {
        self.inner.book().upstream.clone()
    }

    /// Intentions dont le travail est en train de partir, ou dont la CI tourne.
    pub fn publishing(&self) -> Vec<IntentId> {
        self.inner.book().publishing.iter().copied().collect()
    }

    /// Fait suivre la branche d'Atlas Editor maintenant, si le dossier le permet.
    pub fn follow_now(&self) {
        self.runtime.spawn(self.inner.clone().sync_main());
    }

    /// Une lecture des limites de Codex est en cours ; l'échec de la dernière,
    /// s'il y en a un ; l'heure de la dernière lecture réussie.
    pub fn codex_limits_status(&self) -> (bool, Option<String>, Option<u64>) {
        let book = self.inner.book();
        (book.codex_reading, book.codex_error.clone(), book.codex_read_at)
    }

    /// Ce que vaut un point de limite de chaque abonnement, mesuré par ce projet
    /// ou un autre ouvert ici.
    pub fn rates(&self) -> Rates {
        self.inner.rates()
    }

    /// Ce que les agents en cours ont consommé pour chaque intention, en unités
    /// Claude et Codex, pas encore journalisé.
    pub fn live_units(&self) -> BTreeMap<IntentId, (u64, u64)> {
        self.inner.live_units()
    }

    pub fn agents(&self) -> Vec<AgentInfo> {
        let book = self.inner.book();
        book.manager.iter().chain(book.sessions.values()).chain(book.reviewers.values()).map(|r| r.info.clone()).collect()
    }

    pub fn paused(&self) -> bool {
        self.inner.paused()
    }

    /// Pourquoi le manager n'a pas encore répondu dans ce fil, s'il y a autre
    /// chose que « il arrive ». À appeler hors d'une lecture du moteur.
    pub fn manager_wait(&self, intent: IntentId) -> Option<String> {
        let busy_on = self.inner.book().manager.as_ref().map(|m| m.info.target.clone());
        if let Some(other) = busy_on.filter(|t| *t != intent.to_string()) {
            return Some(format!("il répond d’abord sur {other}"));
        }
        let provider = self.inner.manager_provider();
        let now = now_ms();
        self.inner.engine.read(|s| {
            let i = s.intents.get(&intent)?;
            if awaits_other_answers(s, i) {
                return Some("il attend tes réponses à ses autres questions".to_owned());
            }
            (quota_gate(s, provider, now).0 == QuotaGate::Hold)
                .then(|| format!("{} est en pause (limite atteinte ou seuil de tes réglages) ; il répondra à sa réinitialisation", provider.label()))
        })
    }

    /// La tâche dont les vérifications tournent en ce moment ; celles des
    /// autres tâches en vérification attendent leur tour.
    pub fn checks_now(&self) -> Option<TaskId> {
        self.inner.book().checks_now
    }

    /// L'outil de ce fournisseur manque au démarrage : pourquoi, et comment l'installer.
    pub fn missing_cli(&self, provider: Provider) -> Option<String> {
        self.inner.book().missing_cli.get(&provider).map(|why| format!("{why}. {}", crate::clis::install_hint(provider)))
    }

    /// Le fournisseur du manager de ce projet (Codex ou Claude Code).
    pub fn manager_provider(&self) -> Provider {
        self.inner.manager_provider()
    }

    /// Suspend ou reprend le lancement des agents (ceux qui travaillent
    /// continuent). La pause est un réglage du projet : elle tient après un redémarrage.
    pub fn set_paused(&self, paused: bool) {
        {
            let mut book = self.inner.book();
            if !paused {
                book.paused = false;
            }
            book.policy_paused = paused;
        }
        if self.inner.engine.read(|s| s.policy.paused) != paused {
            self.inner.system(tools::POLICY_SET, json!({ "paused": paused }));
        }
        self.inner.engine.poke();
    }

    /// Suspend les lancements et arrête tout de suite les agents au travail ;
    /// leurs tâches reprendront dans leur conversation quand tu reprendras.
    pub fn stop_everything(&self) {
        self.set_paused(true);
        self.stop_all();
    }

    /// Arrête une tâche tout de suite (sa session, ou sa relecture) ; elle
    /// ne repart pas seule, même après un redémarrage : « Relancer » la reprend.
    pub fn stop_task(&self, task: TaskId) -> Result<(), String> {
        let inner = &self.inner;
        let (stage, closed) = inner.engine.read(|s| s.tasks.get(&task).map(|t| (t.stage, t.closed.is_some()))).ok_or_else(|| format!("{task} est introuvable"))?;
        if closed || stage >= Stage::Merged {
            return Err(format!("{task} est déjà finie"));
        }
        let stops: Vec<oneshot::Sender<()>> = {
            let mut guard = inner.book();
            let book = &mut *guard;
            book.held_tasks.insert(task);
            [book.sessions.get_mut(&task), book.reviewers.get_mut(&task)].into_iter().flatten().filter_map(|r| r.stop.take()).collect()
        };
        inner
            .engine
            .call(&Actor::System, tools::TASK_UPDATE, json!({ "task": task, "flag": "interrupted", "activity": "Arrêtée à ta demande : « Relancer » la reprend" }))
            .map_err(|e| e.to_string())?;
        for stop in stops {
            let _ = stop.send(());
        }
        // Ses demandes encore ouvertes n'ont plus personne pour attendre la réponse.
        let open: Vec<DecisionId> = inner.engine.read(|s| s.open_decisions().filter(|d| d.task == Some(task) && d.kind.is_permission()).map(|d| d.id).collect());
        for id in open {
            inner.engine.expire(id, "La tâche a été arrêtée.");
        }
        inner.engine.poke();
        Ok(())
    }

    /// Relance une tâche arrêtée, en échec ou laissée : conversation neuve,
    /// son emplacement de travail garde ce qui est déjà fait.
    pub fn retry_task(&self, task: TaskId) -> Result<(), String> {
        let inner = &self.inner;
        let ok = inner.engine.read(|s| s.tasks.get(&task).is_some_and(|t| t.closed.is_none() && t.stage < Stage::Merged));
        if !ok {
            return Err(format!("{task} est finie : rien à relancer"));
        }
        {
            let mut book = inner.book();
            if book.sessions.contains_key(&task) {
                return Err(format!("{task} travaille déjà"));
            }
            book.held_tasks.remove(&task);
            book.conversations.remove(&task);
            book.fresh.insert(task);
        }
        inner
            .engine
            .call(&Actor::System, tools::TASK_UPDATE, json!({ "task": task, "clear_flag": true, "release_agent": true, "stage": "ready", "activity": "Relancée à ta demande" }))
            .map_err(|e| e.to_string())?;
        // Ce qui demandait quoi faire de cette tâche est réglé.
        let open: Vec<DecisionId> = inner.engine.read(|s| {
            s.open_decisions().filter(|d| d.task == Some(task) && matches!(d.kind, DecisionKind::Fail | DecisionKind::Stuck | DecisionKind::Budget)).map(|d| d.id).collect()
        });
        for id in open {
            inner.engine.expire(id, "Relancée à ta demande.");
        }
        inner.engine.poke();
        Ok(())
    }

    /// Le manager travaille sur cette intention : il s'arrête, sans reprendre
    /// seul. Écrire dans le fil le relance.
    pub fn stop_manager(&self, intent: IntentId) -> bool {
        let Some(stop) = self.inner.take_stop(AgentKind::Manager, &intent.to_string()) else { return false };
        self.inner.book().manager_halted.insert(intent);
        let _ = stop.send(());
        self.inner.say(intent, "Manager arrêté à ta demande. Écris-lui pour qu’il reprenne.".to_owned());
        true
    }

    /// Livre l'intention avec ce qui est fait : ce qui n'a pas commencé ou
    /// pas abouti est laissé (clos), et ses sessions s'arrêtent.
    pub fn deliver_done(&self, intent: IntentId) {
        self.inner.deliver_what_is_done(intent);
        self.inner.engine.poke();
    }

    pub fn config(&self) -> &AgentsConfig {
        &self.inner.config
    }

    /// Sessions en même temps, au plus (environnement, sinon réglage du projet).
    pub fn max_sessions(&self) -> usize {
        self.inner.max_sessions()
    }

    /// Emplacements de travail gardés.
    pub fn slots(&self) -> usize {
        self.inner.slots()
    }

    /// Les sessions exigent un dépôt Git : chacune travaille dans son worktree.
    pub fn sessions_possible(&self) -> bool {
        self.inner.git()
    }

    /// Fait du dossier un dépôt Git (premier commit de ce que son `.gitignore`
    /// garde) pour que les sessions puissent partir. Le résultat arrive dans
    /// « Maintenant ».
    pub fn init_git(&self) {
        let inner = self.inner.clone();
        self.runtime.spawn(async move {
            if inner.git() {
                return;
            }
            let root = inner.engine.root().to_path_buf();
            match tokio::task::spawn_blocking(move || git::init_repo(&root)).await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(commit) => {
                    inner.git.store(true, Ordering::SeqCst);
                    inner.start_git_upkeep();
                    // La note réveille la boucle : les tâches prêtes partent.
                    inner.notice(format!(
                        "Dossier initialisé sous Git : premier commit {commit} sur main, avec tout ce que le .gitignore ne retient pas. Les sessions peuvent travailler."
                    ));
                }
                Err(e) => inner.notice(format!("Git n’a pas pu être initialisé ici : {}", truncate(e.trim(), 400))),
            }
        });
    }

    /// Arrête tous les agents (fermeture d'Atlas Editor).
    pub fn stop_all(&self) {
        let mut guard = self.inner.book();
        let book = &mut *guard;
        for running in book.manager.iter_mut().chain(book.sessions.values_mut()).chain(book.reviewers.values_mut()) {
            if let Some(stop) = running.stop.take() {
                let _ = stop.send(());
            }
        }
    }
}

/// Une réponse d'Atlas Editor encodée dans l'identifiant de l'action : « verbe/cible ».
fn action_id(verb: &str, target: impl std::fmt::Display) -> String {
    format!("{verb}/{target}")
}

impl Inner {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// L'amont relu en dernier, sans garder le verrou des agents.
    fn upstream_now(&self) -> Option<git::Upstream> {
        self.book().upstream.clone()
    }

    /// Plus rien ne part : réglage du projet, ou agents coupés au démarrage.
    fn paused(&self) -> bool {
        let book = self.book();
        book.paused || book.policy_paused
    }

    fn git(&self) -> bool {
        self.git.load(Ordering::SeqCst)
    }

    /// Ce qui ne tourne qu'avec Git, une seule fois : le journal exclu des
    /// commits, les fusions laissées sans vérification, le suivi de la branche.
    fn start_git_upkeep(self: &Arc<Self>) {
        if !self.git() || self.git_upkeep.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            // Le journal d'Atlas Editor n'a rien à faire dans les commits du projet, même
            // avant la première session.
            exclude_data_dir(this.engine.root()).await;
            this.ask_untrack_data_dir().await;
            // Avant toute livraison : les fusions qu'une fermeture a laissées sans vérification.
            this.unchecked().await;
            // La branche du projet suit celle d'Atlas Editor dès que le dossier est propre.
            loop {
                this.refresh_upstream().await;
                this.clone().sync_main().await;
                tokio::time::sleep(FOLLOW_EVERY).await;
            }
        });
    }

    /// Relit l'amont de la branche du projet : l'humain peut en ajouter un
    /// (`git push -u`) ou changer de branche pendant qu'Atlas Editor tourne.
    async fn refresh_upstream(&self) {
        let root = self.engine.root().to_path_buf();
        let up = tokio::task::spawn_blocking(move || git::upstream(&root)).await.unwrap_or(None);
        let changed = {
            let mut book = self.book();
            let changed = book.upstream != up || !book.upstream_read;
            book.upstream = up;
            book.upstream_read = true;
            changed
        };
        if changed {
            self.engine.poke();
        }
    }

    /// Une intention prête doit d'abord partir vers le dépôt distant, et sa
    /// CI finir : lance le push s'il le faut. Vrai tant que ce n'est pas fait.
    fn publication_pending(self: &Arc<Self>, intent: IntentId) -> bool {
        if !self.git() || !self.engine.read(|s| s.policy.publish) {
            return false;
        }
        let up = {
            let book = self.book();
            if book.publishing.contains(&intent) || !book.upstream_read {
                return true;
            }
            book.upstream.clone()
        };
        let Some(up) = up else { return false };
        if !self.engine.read(|s| s.intents.get(&intent).is_some_and(|i| needs_publication(s, i))) {
            return false;
        }
        self.book().publishing.insert(intent);
        tokio::spawn(self.clone().publish(intent, up));
        true
    }

    fn say(&self, intent: IntentId, text: String) {
        let _ = self.engine.call(&Actor::System, tools::INTENT_MESSAGE, json!({ "intent": intent, "text": text }));
    }

    /// Pousse la branche d'Atlas Editor vers l'amont du projet pour une intention
    /// prête (sous le verrou des fusions), puis suit la CI de ce commit jusqu'au
    /// bout. Le résultat est journalisé et dit dans le fil ; le bilan du
    /// manager vient ensuite, avec lui.
    async fn publish(self: Arc<Self>, intent: IntentId, up: git::Upstream) {
        let at = now_ms();
        let first = self.engine.read(|s| s.publications.is_empty());
        let pushed = {
            let _turn = self.merging.lock().await;
            let (root, up) = (self.engine.root().to_path_buf(), up.clone());
            tokio::task::spawn_blocking(move || git::publish(&root, &up)).await.unwrap_or_else(|e| Err(e.to_string()))
        };
        let target = format!("{}/{}", up.remote, up.branch);
        let publication = match pushed {
            Err(e) => {
                let why: Vec<&str> = e.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("hint:")).collect();
                let why = truncate(&why.join(" "), 400);
                Publication { intent, remote: up.remote.clone(), branch: up.branch.clone(), commit: String::new(), error: Some(why), ci: CiReport::without(CiVerdict::Unavailable, "rien n’a été poussé"), at }
            }
            Ok(commit) => {
                // Le même commit déjà poussé pour une autre intention : sa CI vaut pour celle-ci.
                let known = self.engine.read(|s| {
                    s.publications.values().find(|p| p.commit == commit && p.error.is_none() && p.ci.verdict != CiVerdict::TimedOut).map(|p| p.ci.clone())
                });
                let ci = match known {
                    Some(ci) => ci,
                    None => self.watch_ci(intent, &up, &commit).await,
                };
                Publication { intent, remote: up.remote.clone(), branch: up.branch.clone(), commit, error: None, ci, at }
            }
        };
        let link = |r: &zyvro_core::remote::CiRun| format!("[{}]({})", r.name, r.url);
        let links = publication.ci.runs.iter().map(link).collect::<Vec<_>>().join(", ");
        let short = publication.short_commit().to_owned();
        let mut text = match (&publication.error, publication.ci.verdict) {
            (Some(why), _) => format!("Je n’ai pas pu pousser sur {target} : {why}. Ta branche locale a tout le travail ; la livraison le signale."),
            (None, CiVerdict::Passed) => format!("Poussé sur {target} ({short}) : CI réussie, {links}."),
            (None, CiVerdict::Failed) => format!("Poussé sur {target} ({short}) : {}, {links}. Le manager planifie la correction.", publication.ci.summary()),
            (None, CiVerdict::None) => format!("Poussé sur {target} ({short}) ; aucune CI n’a démarré pour ce commit."),
            (None, CiVerdict::Unavailable) => format!("Poussé sur {target} ({short}) ; {}.", publication.ci.summary()),
            (None, CiVerdict::TimedOut) => format!("Poussé sur {target} ({short}) ; la CI tourne encore après {}, je ne l’attends plus : {links}.", format_duration(CI_TIMEOUT.as_millis() as u64)),
        };
        if first {
            text.push_str(" Atlas Editor pousse désormais seul quand une intention est prête, et suit la CI ; ça se coupe dans les Réglages (« Pousser et suivre la CI »).");
        }
        self.say(intent, text);
        let _ = self.engine.record(vec![EventKind::Published { publication }]);
        self.book().publishing.remove(&intent);
        self.engine.poke();
    }

    /// Attend les workflows que le push a lancés pour ce commit, puis rend leur
    /// verdict, avec les jobs en échec et la fin de leur journal.
    async fn watch_ci(&self, intent: IntentId, up: &git::Upstream, commit: &str) -> CiReport {
        if !up.on_github() {
            return CiReport::without(CiVerdict::Unavailable, "le dépôt distant n’est pas sur GitHub");
        }
        let root = self.engine.root().to_path_buf();
        let ready = {
            let root = root.clone();
            tokio::task::spawn_blocking(move || ci::ready(&root)).await.unwrap_or_else(|e| Err(e.to_string()))
        };
        if let Err(why) = ready {
            return CiReport::without(CiVerdict::Unavailable, why);
        }
        let started = std::time::Instant::now();
        let (mut announced, mut errors) = (false, 0);
        loop {
            if self.engine.read(|s| s.intents.get(&intent).is_none_or(|i| i.status == IntentStatus::Dropped)) {
                return CiReport::without(CiVerdict::Unavailable, "intention abandonnée pendant la CI");
            }
            let listed = {
                let (root, commit) = (root.clone(), commit.to_owned());
                tokio::task::spawn_blocking(move || ci::runs(&root, &commit)).await.unwrap_or_else(|e| Err(e.to_string()))
            };
            match listed {
                Err(e) => {
                    errors += 1;
                    if errors >= CI_ERRORS {
                        return CiReport::without(CiVerdict::Unavailable, truncate(e.trim(), 300));
                    }
                }
                Ok(runs) if runs.is_empty() => {
                    errors = 0;
                    if started.elapsed() > CI_APPEAR {
                        return CiReport::of(Vec::new(), None);
                    }
                }
                Ok(mut runs) => {
                    errors = 0;
                    if !announced {
                        announced = true;
                        let links: Vec<String> = runs.iter().map(|r| format!("[{}]({})", r.name, r.url)).collect();
                        self.say(intent, format!("Poussé sur {}/{} ({}). La CI tourne : {} ; le bilan attend son résultat.", up.remote, up.branch, &commit[..commit.len().min(7)], links.join(", ")));
                    }
                    let done = runs.iter().all(|r| !r.conclusion.is_empty());
                    if done || started.elapsed() > CI_TIMEOUT {
                        let root2 = root.clone();
                        let (runs, log) = tokio::task::spawn_blocking(move || {
                            for run in runs.iter_mut().filter(|r| !r.conclusion.is_empty()) {
                                ci::add_jobs(&root2, run);
                            }
                            let log = runs.iter().find(|r| !r.conclusion.is_empty() && !r.passed()).and_then(|r| ci::failed_log(&root2, r.id));
                            (runs, log)
                        })
                        .await
                        .unwrap_or_default();
                        if !done {
                            return CiReport { verdict: CiVerdict::TimedOut, runs, note: None };
                        }
                        return CiReport::of(runs, log);
                    }
                }
            }
            tokio::time::sleep(CI_POLL).await;
        }
    }

    /// Le projet a commité `.zyvro/` : l'humain choisit, une fois, de l'en
    /// retirer (un commit sur sa branche). La branche suit de toute façon.
    async fn ask_untrack_data_dir(&self) {
        let root = self.engine.root().to_path_buf();
        if !tokio::task::spawn_blocking(move || git::tracks_data_dir(&root)).await.unwrap_or(false) {
            return;
        }
        let untrack = action_id("untrack", DATA_TARGET);
        if self.engine.read(|s| s.decisions.values().any(|d| d.actions.iter().any(|a| a.id == untrack))) {
            return;
        }
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "question",
                "title": "Le dossier .zyvro est commité dans ton dépôt",
                "body": "Son journal change à chaque action d’Atlas Editor : il n’a rien à faire dans l’historique de ton projet, ni dans les dossiers des sessions. Je peux le retirer du suivi de Git en un commit sur ta branche ; les fichiers restent sur ton disque.",
                "facts": [{ "label": "Commit", "text": "git rm -r --cached .zyvro, puis « Retire .zyvro du suivi Git »" }],
                "actions": [
                    { "id": untrack, "label": "Le retirer du suivi", "key": "R", "variant": "primary" },
                    { "id": action_id("keep", DATA_TARGET), "label": "Le garder", "key": "L", "variant": "secondary" }
                ]
            }),
        );
    }

    /// Retire `.zyvro/` du suivi, sous le verrou des fusions : la branche du
    /// projet ne bouge pas pendant ce commit.
    async fn untrack_data_dir(self: Arc<Self>) {
        let _turn = self.merging.lock().await;
        let root = self.engine.root().to_path_buf();
        match tokio::task::spawn_blocking(move || git::untrack_data_dir(&root)).await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(commit) => self.notice(format!("Le dossier .zyvro n’est plus suivi par Git (commit {commit} sur ta branche). Ses fichiers sont toujours là.")),
            Err(e) => self.notice(format!("Le dossier .zyvro n’a pas pu sortir du suivi de Git : {}", truncate(e.trim(), 300))),
        }
    }

    fn system(&self, tool: &str, input: Value) -> Option<Value> {
        self.engine.call(&Actor::System, tool, input).ok()
    }

    /// Journalise un lancement terminé et ce qu'il a consommé.
    fn record_run(&self, run: Run) {
        let _ = self.engine.record(vec![EventKind::RunRecorded { run }]);
    }

    /// Journalise les limites rapportées par une CLI, seulement si elles ont changé.
    /// Et les fait connaître aux autres projets ouverts : l'abonnement est le même.
    fn observe_limits(&self, limits: &[UsageLimit]) {
        share_limits(limits);
        self.adopt_limits(limits);
    }

    /// Journalise ces limites quand elles apprennent quelque chose de neuf à ce projet.
    fn adopt_limits(&self, limits: &[UsageLimit]) {
        let fresh: Vec<EventKind> = self.engine.read(|s| {
            limits
                .iter()
                .filter(|l| teaches(s.costs.limit(l.provider, &l.window), l))
                .map(|l| EventKind::UsageObserved { limit: l.clone() })
                .collect()
        });
        let _ = self.engine.record(fresh);
    }

    /// Ce que vaut un point de limite : la meilleure mesure de ce projet et des
    /// autres ouverts ici (l'abonnement est le même).
    fn rates(&self) -> Rates {
        let own = self.engine.read(|s| Rates::of(&s.costs));
        let Ok(mut shared) = SHARED_RATES.lock() else { return own };
        let mut best = |rate: Rate| {
            let known = shared.get(&rate.provider).copied();
            let best = known.map_or(rate, |k| rate.best(k));
            if best.measured {
                shared.insert(rate.provider, best);
            }
            best
        };
        Rates { claude: best(own.claude), codex: best(own.codex) }
    }

    /// Consommation des agents en cours, par intention (unités Claude, Codex).
    fn live_units(&self) -> BTreeMap<IntentId, (u64, u64)> {
        let agents: Vec<AgentInfo> = {
            let book = self.book();
            book.manager.iter().chain(book.sessions.values()).chain(book.reviewers.values()).map(|r| r.info.clone()).collect()
        };
        let mut out: BTreeMap<IntentId, (u64, u64)> = BTreeMap::new();
        for a in agents {
            let intent = match a.target.parse::<IntentId>() {
                Ok(i) => Some(i),
                Err(_) => a.target.parse::<TaskId>().ok().and_then(|t| self.engine.read(|s| s.tasks.get(&t).map(|t| t.intent))),
            };
            let Some(intent) = intent else { continue };
            let units = zyvro_core::quota::units(a.provider, a.choice.as_deref(), a.tokens);
            let entry = out.entry(intent).or_default();
            match a.provider {
                Provider::Claude => entry.0 += units,
                Provider::Codex => entry.1 += units,
            }
        }
        out
    }

    /// Fait respecter le plafond des intentions : prévient à 80 %, ne lance
    /// plus rien pour elles au plafond et demande à l'humain, arrête leurs
    /// sessions au-delà de 115 %.
    fn enforce_budgets(&self) {
        let rates = self.rates();
        let live = self.live_units();
        let standings = self.engine.read(|s| budget_standings(s, &live, &rates));
        // Un plafond relevé autrement (fil, outil) rend la question sans objet.
        let stale: Vec<DecisionId> = self.engine.read(|s| {
            s.open_decisions()
                .filter(|d| d.requested_by == Actor::System && d.kind == DecisionKind::Budget)
                // Seulement le plafond de l'intention : le budget d'une tâche a sa propre question.
                .filter(|d| d.task.is_none())
                .filter(|d| d.intent.is_some_and(|i| !budget::reached(s, i)))
                .map(|d| d.id)
                .collect()
        });
        for id in stale {
            self.engine.expire(id, "Le plafond a été relevé.");
        }
        for (intent, st, reached) in standings {
            if !reached && st.used >= 1.0 {
                let _ = self.engine.record(vec![EventKind::IntentBudgetReached { intent, percent: st.spent.claude }]);
                let ask = self.engine.read(|s| s.intents.get(&intent).map(|i| budget_ask(s, i, &st, &rates)));
                if let Some(ask) = ask {
                    self.system(tools::ASK_HUMAN, ask);
                }
                self.notice(format!(
                    "{intent} a atteint son plafond ({}) : Atlas Editor ne lance plus de session pour elle ; les agents en cours finissent leur tour. À toi de le relever, de livrer ce qui est fait ou d’abandonner.",
                    budget::cap_label(st.cap)
                ));
            } else if !reached && st.used >= budget::WARN_SHARE && self.book().budget_warned.insert((intent, st.cap)) {
                self.notice(format!(
                    "{intent} a consommé {} de la semaine Claude, {} % de son plafond ({}).",
                    format_percent(st.spent.claude),
                    (st.used * 100.0).round(),
                    budget::cap_label(st.cap)
                ));
            }
            if reached && st.used >= budget::STOP_SHARE {
                let tasks: HashSet<TaskId> = self.engine.read(|s| s.tasks.values().filter(|t| t.intent == intent).map(|t| t.id).collect());
                let mut stopped = Vec::new();
                {
                    let mut book = self.book();
                    for (task, running) in book.sessions.iter_mut().filter(|(t, _)| tasks.contains(t)) {
                        if let Some(stop) = running.stop.take() {
                            let _ = stop.send(());
                            stopped.push(*task);
                        }
                    }
                    for task in &stopped {
                        book.resume_note.insert(*task, BUDGET_RESUME);
                    }
                }
                if !stopped.is_empty() && self.book().budget_stopped.insert((intent, st.cap)) {
                    let list: Vec<String> = stopped.iter().map(ToString::to_string).collect();
                    self.notice(format!(
                        "{intent} dépasse son plafond de plus de 15 % ({}) : sessions arrêtées ({}). Elles reprendront leur conversation si tu relèves le plafond.",
                        format_percent(st.spent.claude),
                        list.join(", ")
                    ));
                }
            }
        }
    }

    /// Le chien de garde : arrête ce qui ne avance plus (agent muet, session
    /// sans fin, tâche relancée en boucle) et le dit.
    fn watch(&self) {
        let now = now_ms();
        let agents: Vec<AgentInfo> = {
            let book = self.book();
            book.manager.iter().chain(book.sessions.values()).chain(book.reviewers.values()).map(|r| r.info.clone()).collect()
        };
        let mut findings = watchdog::agents(&agents, now, &self.watch);
        findings.extend(self.engine.read(|s| watchdog::relaunched(s, &self.watch)));
        for finding in findings {
            self.intervene(finding);
        }
    }

    /// Prend le bouton d'arrêt d'un agent en cours : `None` s'il n'y est plus ou
    /// qu'il a déjà été arrêté (on n'intervient qu'une fois).
    fn take_stop(&self, kind: AgentKind, target: &str) -> Option<oneshot::Sender<()>> {
        let mut book = self.book();
        let running = match kind {
            AgentKind::Manager => book.manager.as_mut().filter(|m| m.info.target == target),
            AgentKind::Session => target.parse::<TaskId>().ok().and_then(|t| book.sessions.get_mut(&t)),
            AgentKind::Reviewer => target.parse::<TaskId>().ok().and_then(|t| book.reviewers.get_mut(&t)),
        };
        running.and_then(|r| r.stop.take())
    }

    /// Retient une tâche arrêtée par le chien de garde et demande à l'humain.
    fn hold_stuck(&self, task: TaskId, why: &str) {
        self.book().held_tasks.insert(task);
        self.system(tools::TASK_UPDATE, json!({ "task": task, "flag": "interrupted", "activity": truncate(&format!("Arrêtée par le chien de garde : {why}"), 240) }));
        let title = self.engine.read(|s| s.tasks.get(&task).map(|t| t.title.clone())).unwrap_or_default();
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "stuck",
                "task": task,
                "title": format!("{task} arrêtée : {why}"),
                "body": format!("« {title} » ne repartira pas seule. Relancée, elle prend une conversation neuve ; son emplacement de travail garde ce qui est déjà fait."),
                "actions": [
                    { "id": action_id("retry", task), "label": "Relancer", "key": "E", "variant": "primary" },
                    { "id": action_id("close", task), "label": "Clore : déjà fait", "key": "C", "variant": "secondary" },
                    { "id": action_id("stop", task), "label": "Laisser", "key": "L", "variant": "ghost" }
                ]
            }),
        );
    }

    fn intervene(&self, finding: Finding) {
        let minutes = |ms: u64| format_duration(ms);
        match finding {
            Finding::Silent { kind: AgentKind::Session, target, silent_ms } => {
                let Ok(task) = target.parse::<TaskId>() else { return };
                let Some(stop) = self.take_stop(AgentKind::Session, &target) else { return };
                let _ = stop.send(());
                let why = format!("muette depuis {}", minutes(silent_ms));
                self.hold_stuck(task, &why);
                self.notice(format!("Chien de garde : la session de {task} n’écrivait plus rien depuis {} ; arrêtée et retenue, elle attend ta décision.", minutes(silent_ms)));
            }
            Finding::TooLong { task, running_ms } => {
                let Some(stop) = self.take_stop(AgentKind::Session, &task.to_string()) else { return };
                let _ = stop.send(());
                let why = format!("au travail depuis {}", minutes(running_ms));
                self.hold_stuck(task, &why);
                self.notice(format!("Chien de garde : la session de {task} travaillait depuis {} ; arrêtée et retenue, elle attend ta décision.", minutes(running_ms)));
            }
            Finding::Silent { kind: AgentKind::Reviewer, target, silent_ms } => {
                let Ok(task) = target.parse::<TaskId>() else { return };
                let Some(stop) = self.take_stop(AgentKind::Reviewer, &target) else { return };
                self.book().review_skipped.insert(task, format!("le relecteur n’écrivait plus rien depuis {} : le chien de garde l’a arrêté", minutes(silent_ms)));
                let _ = stop.send(());
                self.notice(format!("Chien de garde : le relecteur de {task} était muet depuis {} ; arrêté, tu relis sans lui.", minutes(silent_ms)));
            }
            Finding::Silent { kind: AgentKind::Manager, target, silent_ms } => {
                let Ok(intent) = target.parse::<IntentId>() else { return };
                let Some(stop) = self.take_stop(AgentKind::Manager, &target) else { return };
                let _ = stop.send(());
                self.system(
                    tools::ASK_HUMAN,
                    json!({
                        "kind": "stuck",
                        "intent": intent,
                        "title": format!("Le manager ne répondait plus sur {intent}"),
                        "body": format!("Il n’avait rien écrit depuis {} : le chien de garde l’a arrêté. Relancé, il reprend le fil depuis sa dernière réponse.", minutes(silent_ms)),
                        "actions": [
                            { "id": action_id("retry", intent), "label": "Relancer le manager", "key": "E", "variant": "primary" },
                            { "id": action_id("drop", intent), "label": "Abandonner l’intention", "key": "X", "variant": "danger" }
                        ]
                    }),
                );
                self.notice(format!("Chien de garde : le manager était muet depuis {} sur {intent} ; arrêté, il attend ta décision.", minutes(silent_ms)));
            }
            Finding::Relaunched { task, runs } => {
                let why = format!("relancée {runs} fois sans aboutir");
                self.hold_stuck(task, &why);
                self.notice(format!("Chien de garde : {task} a eu {runs} sessions depuis ta dernière réponse sans aboutir ; retenue, elle attend ta décision."));
            }
        }
    }

    /// Peut-on lancer une session Claude Code de plus ? Non quand une limite
    /// de l'abonnement atteint le seuil des réglages, ou est épuisée.
    fn claude_allows_sessions(&self) -> bool {
        self.quota(Provider::Claude) == QuotaGate::Open
    }

    /// Ce que le forfait d'un fournisseur permet, d'après les limites observées
    /// et le seuil des réglages. L'humain est prévenu une fois par fenêtre.
    fn quota(&self, provider: Provider) -> QuotaGate {
        // Ce que les autres projets ouverts ont vu de l'abonnement compte aussi.
        let shared = SHARED_LIMITS.lock().map(|l| l.clone()).unwrap_or_default();
        self.adopt_limits(&shared);
        let now = now_ms();
        let (gate, stale, held, pause_at) = self.engine.read(|s| {
            let (gate, stale) = quota_gate(s, provider, now);
            let held = (gate == QuotaGate::Hold).then(|| s.costs.tightest(provider, now).cloned()).flatten();
            (gate, stale, held, s.policy.pause_at)
        });
        for (id, why) in stale {
            self.engine.expire(id, why);
        }
        if let Some(limit) = held
            && self.book().quota_noticed.insert(limit.key())
        {
            let reset = limit.resets_at.map_or_else(
                || "à sa réinitialisation".to_owned(),
                |r| format!("à sa réinitialisation, {} (dans {})", format_moment(r, now, local_offset_minutes()), format_duration(r.saturating_sub(now))),
            );
            let why = if limit.exhausted() { "la limite est atteinte".to_owned() } else { format!("ton réglage met les agents en pause à {pause_at} %") };
            self.notice(format!(
                "{} à {} % ({}) : {why}. Atlas Editor ne lance plus d’agent sur cet abonnement et reprendra {reset}. Le seuil se règle dans les Réglages.",
                limit.provider.label(),
                limit.percent,
                limit.window_label()
            ));
        }
        gate
    }

    /// La tâche a son emplacement de travail, ou il en reste un de libre.
    fn has_room(&self, task: TaskId) -> bool {
        let root = self.engine.root().to_path_buf();
        if git::task_dir(&root, task).is_some() {
            return true;
        }
        let alive = self.engine.read(alive_tasks);
        let held = git::slots(&root).into_iter().filter(|(_, _, t)| t.is_some_and(|t| alive.contains(&t))).count();
        held < self.slots()
    }

    /// Sessions en même temps, au plus : imposé par l'environnement, sinon le réglage.
    fn max_sessions(&self) -> usize {
        self.config.max_sessions.unwrap_or_else(|| usize::from(self.engine.read(|s| s.policy.max_sessions)))
    }

    /// Emplacements de travail gardés : imposés, sinon un de plus que de sessions.
    fn slots(&self) -> usize {
        self.config.slots.unwrap_or_else(|| self.max_sessions() + 1)
    }

    /// Fait suivre la branche d'Atlas Editor à celle du projet, sous le verrou des
    /// fusions ; si l'humain a commité de son côté, son travail est intégré
    /// d'abord. Rien ne bouge tant que la branche d'Atlas Editor ne passe plus ses
    /// vérifications.
    async fn sync_main(self: Arc<Self>) {
        let _turn = self.merging.lock().await;
        // Une vérification après fusion interrompue (Atlas Editor fermé pendant
        // qu'elle tournait) est refaite avant que quoi que ce soit ne suive.
        if !self.main_broken()
            && let Some(command) = self.engine.read(|s| s.checks.as_ref().and_then(|c| c.after_merge.clone()))
            && let Some((commit, task)) = self.unchecked().await.into_iter().next()
        {
            self.check_main(task, commit, git::INTEGRATION.to_owned(), command).await;
            return;
        }
        self.follow_locked().await;
    }

    /// Les fusions que la vérification après fusion n'a pas couvertes, la plus
    /// récente d'abord (rien quand le projet n'en a pas) ; tenues à jour dans le carnet.
    async fn unchecked(&self) -> Vec<(String, TaskId)> {
        let configured = self.engine.read(|s| s.checks.as_ref().is_some_and(|c| c.after_merge.is_some()));
        let merges = if configured {
            let root = self.engine.root().to_path_buf();
            let checked = self.engine.read(|s| s.main_check.as_ref().map(|c| c.run.commit.clone()));
            tokio::task::spawn_blocking(move || git::unchecked_merges(&root, checked.as_deref())).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let tasks: HashSet<TaskId> = merges.iter().map(|(_, t)| *t).collect();
        let changed = {
            let mut book = self.book();
            let changed = book.unchecked != tasks;
            book.unchecked = tasks;
            changed
        };
        if changed {
            self.engine.poke();
        }
        merges
    }

    /// Comme [`Self::sync_main`] ; l'appelant tient le verrou des fusions.
    async fn follow_locked(&self) {
        if self.main_broken() {
            return;
        }
        // Rien de non vérifié ne passe sur la branche du projet.
        if !self.unchecked().await.is_empty() {
            return;
        }
        let root = self.engine.root().to_path_buf();
        let state = tokio::task::spawn_blocking(move || {
            let state = git::follow(&root);
            match state {
                git::Follow::Diverged(_) => match git::integration(&root) {
                    Ok(_) => git::follow(&root),
                    Err(e) => git::Follow::Failed(e),
                },
                other => other,
            }
        })
        .await
        .unwrap_or_else(|e| git::Follow::Failed(e.to_string()));
        if let git::Follow::Advanced(n) = &state {
            let branch = crate::engine::git_branch(self.engine.root()).unwrap_or_else(|| "La branche du projet".to_owned());
            self.notice(format!("{branch} a suivi la branche d’Atlas Editor : {n} commit{} de plus.", if *n > 1 { "s" } else { "" }));
        }
        let changed = {
            let mut book = self.book();
            let changed = book.follow.as_ref() != Some(&state);
            book.follow = Some(state);
            changed
        };
        if changed {
            self.engine.poke();
        }
    }

    /// Une tâche retenue (budget, échec, chien de garde) que le manager ou
    /// l'humain a remise en route lui-même (drapeau levé, prête, plus de
    /// décision ouverte) repart : la retenir encore la bloquerait sans fin.
    /// Si elle a dépassé son budget, il est relevé d'autant, plus la moitié.
    fn release_resumed(&self) {
        let held: Vec<TaskId> = self.book().held_tasks.iter().copied().collect();
        if held.is_empty() {
            return;
        }
        let resumed: Vec<(TaskId, u64)> = self.engine.read(|s| resumed_tasks(s, &held));
        for (task, raise) in resumed {
            self.book().held_tasks.remove(&task);
            if raise > 0 {
                self.system(tools::TASK_UPDATE, json!({ "task": task, "budget_add": raise, "activity": "Reprise demandée : budget relevé pour qu’elle finisse" }));
            }
            self.engine.poke();
        }
    }

    /// Ce qui reste n'est pas fait : laissé (clos), ses sessions arrêtées ;
    /// l'intention se livre avec ce qui est fusionné.
    fn deliver_what_is_done(&self, intent: IntentId) {
        let open: Vec<TaskId> =
            self.engine.read(|s| s.tasks.values().filter(|t| t.intent == intent && t.closed.is_none() && t.stage < Stage::Review).map(|t| t.id).collect());
        {
            let mut book = self.book();
            for task in &open {
                if let Some(stop) = book.sessions.get_mut(task).and_then(|r| r.stop.take()) {
                    let _ = stop.send(());
                }
            }
        }
        for task in open {
            self.system(tools::TASK_UPDATE, json!({ "task": task, "close": "Laissée : l’intention est livrée avec ce qui est fait" }));
        }
    }

    /// Une intention abandonnée s'arrête vraiment : son manager, ses sessions
    /// et ses relecteurs s'arrêtent, ses décisions encore ouvertes se closent.
    fn sweep_dropped(&self) {
        let (dropped, decisions) = self.engine.read(dropped_leftovers);
        if dropped.is_empty() {
            return;
        }
        for id in decisions {
            self.engine.expire(id, "L’intention est abandonnée.");
        }
        let manager = self.book().manager.as_ref().and_then(|m| m.info.target.parse::<IntentId>().ok()).filter(|i| dropped.contains(i));
        if let Some(intent) = manager
            && let Some(stop) = self.take_stop(AgentKind::Manager, &intent.to_string())
        {
            let _ = stop.send(());
        }
        let busy: HashSet<TaskId> = {
            let book = self.book();
            book.sessions.iter().chain(book.reviewers.iter()).filter(|(_, r)| r.stop.is_some()).map(|(t, _)| *t).collect()
        };
        if busy.is_empty() {
            return;
        }
        let gone: HashSet<IntentId> = self.engine.read(|s| busy.iter().filter_map(|t| s.tasks.get(t)).map(|t| t.intent).filter(|i| dropped.contains(i)).collect());
        for intent in gone {
            self.stop_intent_agents(intent);
        }
    }

    /// Arrête les agents qui travaillent pour une intention (sessions, relecteurs).
    fn stop_intent_agents(&self, intent: IntentId) {
        let tasks: HashSet<TaskId> = self.engine.read(|s| s.tasks.values().filter(|t| t.intent == intent).map(|t| t.id).collect());
        let mut guard = self.book();
        let book = &mut *guard;
        for (task, running) in book.sessions.iter_mut().chain(book.reviewers.iter_mut()) {
            if tasks.contains(task)
                && let Some(stop) = running.stop.take()
            {
                let _ = stop.send(());
            }
        }
    }

    /// Revient sur une intention, sous le verrou des fusions : rien d'autre
    /// ne fusionne pendant ce temps.
    async fn revert_intent(self: Arc<Self>, id: IntentId) {
        self.book().reverting.insert(id);
        let _turn = self.merging.lock().await;
        self.revert_intent_locked(id).await;
        self.book().reverting.remove(&id);
        self.engine.poke();
    }

    async fn revert_intent_locked(self: &Arc<Self>, id: IntentId) {
        let Some(intent) = self.engine.read(|s| s.intents.get(&id).cloned()) else { return };
        if intent.status == IntentStatus::Dropped {
            return;
        }
        self.stop_intent_agents(id);
        let root = self.engine.root().to_path_buf();
        let tasks = intent.tasks.clone();
        let message = format!("Annule l’intention {id} : {}", intent.title());
        let outcome = tokio::task::spawn_blocking(move || -> Result<Option<(String, Vec<TaskId>)>, String> {
            let merges = git::live_merges(&root, &tasks)?;
            if merges.is_empty() {
                return Ok(None);
            }
            let undone: Vec<TaskId> = merges.iter().map(|(_, t)| *t).collect();
            let shas: Vec<String> = merges.into_iter().map(|(sha, _)| sha).collect();
            let list: Vec<String> = undone.iter().map(ToString::to_string).collect();
            let full = format!("{message}\n\nFusions annulées : {}.", list.join(", "));
            git::revert_merges(&root, &shas, &full).map(|commit| Some((commit, undone)))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let say = |text: String| {
            let _ = self.engine.call(&Actor::System, tools::INTENT_MESSAGE, json!({ "intent": id, "text": text }));
        };
        match outcome {
            Ok(Some((commit, undone))) => {
                let list: Vec<String> = undone.iter().map(ToString::to_string).collect();
                say(format!(
                    "Atlas Editor est revenu sur cette intention : les fusions de {} sont annulées dans sa branche, en un commit ({commit}), et ta branche suivra dès que ton dossier sera propre. Elle est abandonnée ; son travail reste dans l’historique Git.",
                    list.join(", ")
                ));
                for task in &undone {
                    self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": format!("Fusion annulée avec l’intention ({commit})") }));
                }
                self.system(tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" }));
                self.notice(format!("Retour sur {id} : {} annulées dans la branche d’Atlas Editor ({commit}).", list.join(", ")));
                self.follow_locked().await;
            }
            Ok(None) => {
                say("Rien de cette intention n’avait été fusionné : elle est abandonnée, sans rien changer au projet.".to_owned());
                self.system(tools::INTENT_UPDATE, json!({ "intent": id, "status": "dropped" }));
            }
            Err(e) => {
                self.system(
                    tools::ASK_HUMAN,
                    json!({
                        "kind": "fail",
                        "title": format!("Le retour sur {id} n’a pas pu se faire"),
                        "intent": id,
                        "body": format!("Rien n’a changé dans le projet. Git a répondu : {}", truncate(e.lines().last().unwrap_or(&e).trim(), 400)),
                        "actions": [
                            { "id": action_id("revert", id), "label": "Réessayer", "key": "R", "variant": "primary" },
                            { "id": action_id("leave", id), "label": "Laisser ainsi", "key": "L", "variant": "ghost" }
                        ]
                    }),
                );
            }
        }
    }

    /// L'emplacement de travail d'une tâche : le sien, ou un libre où elle
    /// s'installe. Une erreur dit pourquoi ; « aucun » si tout est pris.
    async fn workdir(&self, task: TaskId) -> Result<PathBuf, String> {
        let alive = self.engine.read(alive_tasks);
        let (root, slots) = (self.engine.root().to_path_buf(), self.slots());
        exclude_data_dir(&root).await;
        tokio::task::spawn_blocking(move || git::take_slot(&root, task, slots, &|t| alive.contains(&t)))
            .await
            .map_err(|e| e.to_string())?
            .and_then(|dir| dir.ok_or_else(|| format!("les {slots} emplacements de travail sont pris")))
    }

    /// Ce qu'Atlas Editor a fait seul : dans le fil « Atelier ».
    fn notice(&self, text: String) {
        let _ = self.engine.record(vec![EventKind::Notice { text }]);
    }

    /// Répond tout de suite, au nom des réglages, à une décision qu'Atlas Editor
    /// vient de poser : elle reste dans l'historique avec sa raison. Avec
    /// `applied_here`, l'appelant applique la réponse lui-même : le passage
    /// suivant ne doit pas l'appliquer une seconde fois.
    fn answer_now(&self, asked: Option<Value>, answer: String, why: &str, applied_here: bool) -> Option<DecisionId> {
        let id: DecisionId = asked.as_ref()?["decision"].as_str()?.parse().ok()?;
        if applied_here {
            self.book().handled.insert(id);
        }
        if self.system(tools::DECISION_RESOLVE, json!({ "decision": id, "answer": answer, "note": why })).is_none() {
            self.book().handled.remove(&id);
            return None;
        }
        Some(id)
    }

    /// Lit les limites de Codex auprès de son app-server et les journalise si
    /// elles ont changé.
    async fn read_codex_limits(self: Arc<Self>) {
        {
            let mut book = self.book();
            if book.codex_reading {
                return;
            }
            book.codex_reading = true;
        }
        self.engine.poke();
        let error = match crate::codex_limits::read(&self.config.codex, crate::codex_limits::READ_TIMEOUT).await {
            Ok(read) => {
                let limits = UsageLimit::from_codex_read(&read, now_ms());
                if limits.is_empty() {
                    Some("Codex ne donne pas de limite pour ce compte (connexion par clé d’API ?)".to_owned())
                } else {
                    self.observe_limits(&limits);
                    None
                }
            }
            Err(e) => Some(e),
        };
        {
            let mut book = self.book();
            book.codex_reading = false;
            if error.is_none() {
                book.codex_read_at = Some(now_ms());
            }
            book.codex_error = error;
        }
        self.engine.poke();
    }

    /// La note sur les limites que le manager doit connaître pour découper.
    fn limits_note(&self) -> Option<String> {
        let now = now_ms();
        let limit = self.engine.read(|s| s.costs.tightest(Provider::Claude, now).cloned())?;
        (limit.percent >= zyvro_core::cost::QUOTA_WARN_PERCENT).then(|| {
            let reset = limit.resets_at.map_or_else(String::new, |r| format!(", réinitialisée dans {}", format_duration(r.saturating_sub(now))));
            format!(
                "Attention : la limite {} de l’abonnement Claude, que consomment les sessions, est à {} %{reset}. Découpe au plus juste : peu de tâches, budgets serrés.",
                limit.window_label(),
                limit.percent
            )
        })
    }

    async fn run(self: Arc<Self>) {
        // Les outils sont-ils là ? Vu avant le premier lancement : ce qui manque
        // se dit tout de suite, plutôt qu'en un échec par agent.
        if self.config.enabled {
            let programs = [(Provider::Claude, self.config.claude.clone()), (Provider::Codex, self.config.codex.clone())];
            if let Ok(found) = tokio::task::spawn_blocking(move || programs.map(|(p, program)| (p, crate::clis::missing(&program)))).await {
                let mut book = self.book();
                for (provider, why) in found {
                    if let Some(why) = why {
                        book.missing_cli.insert(provider, why);
                    }
                }
            }
        }
        self.start_git_upkeep();
        // Les vieux journaux d'agents ne s'accumulent pas sans fin.
        let root = self.engine.root().to_path_buf();
        tokio::task::spawn_blocking(move || purge_old_logs(&root, LOGS_KEPT));
        // Les réponses déjà données avant ce démarrage ne sont pas rejouées.
        let resolved: Vec<DecisionId> = self.engine.read(|s| {
            s.decisions.values().filter(|d| d.requested_by == Actor::System && !d.is_open()).map(|d| d.id).collect()
        });
        self.book().handled.extend(resolved);
        self.recover_orphans();
        let approved: Vec<TaskId> = self.engine.read(|s| {
            s.tasks_in(Stage::Approved)
                .filter(|t| !s.open_decisions().any(|d| d.task == Some(t.id) && d.kind == DecisionKind::Merge))
                .map(|t| t.id)
                .collect()
        });
        for task in approved {
            self.start_merge(task);
        }

        // Un réveil régulier : les budgets se suivent pendant que les agents
        // travaillent, sans attendre un événement du journal.
        let engine = self.engine.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH_EVERY).await;
                engine.poke();
            }
        });
        let mut changes = self.engine.changes();
        loop {
            self.tick();
            if changes.next().await.is_none() {
                break;
            }
        }
    }

    /// Tâches restées « en cours » après un arrêt d'Atlas Editor : elles redeviennent prêtes.
    fn recover_orphans(&self) {
        let orphans: Vec<TaskId> = self.engine.read(|s| {
            s.tasks
                .values()
                .filter(|t| t.agent.is_some() && matches!(t.stage, Stage::Running | Stage::Verifying))
                .map(|t| t.id)
                .collect()
        });
        // Aucune session ne tourne au démarrage : leurs demandes de permission
        // restées ouvertes n'attendent plus personne, et retiendraient leur tâche.
        let stale: Vec<DecisionId> = self.engine.read(|s| s.open_decisions().filter(|d| d.kind.is_permission()).map(|d| d.id).collect());
        for id in stale {
            self.engine.expire(id, "Atlas Editor a été fermé pendant la session ; elle redemandera si besoin.");
        }
        let root = self.engine.root().to_path_buf();
        for task in orphans {
            // La conversation reprend là où elle en était, plutôt que de tout relire.
            if let Some(conversation) = last_conversation(&root, task) {
                let mut book = self.book();
                book.conversations.insert(task, conversation);
                book.interrupted.insert(task);
            }
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task, "stage": "ready", "release_agent": true, "clear_flag": true, "activity": "Reprise : Atlas Editor avait été fermé pendant la session" }),
            );
        }
        // Un tour du manager coupé par la fermeture : le fil lui revient, sauf si
        // une question ou un échec attend déjà ta réponse sur ce fil.
        for (intent, upto) in self.engine.read(cut_turns) {
            let _ = self.engine.record(vec![EventKind::IntentRead { intent, upto }]);
        }
        // Une vérification ou une relecture interrompue par la fermeture sera refaite.
        let interrupted: Vec<(TaskId, Vec<Value>)> = self.engine.read(|s| {
            s.tasks_in(Stage::Review)
                .map(|t| {
                    let gates: Vec<Value> = [GateKind::Build, GateKind::Tests, GateKind::Format, GateKind::Review]
                        .into_iter()
                        .filter(|g| t.gates.get(*g) == GateState::Running)
                        .map(|g| json!({ "gate": g, "state": "pending" }))
                        .collect();
                    (t.id, gates)
                })
                .filter(|(_, gates)| !gates.is_empty())
                .collect()
        });
        for (task, gates) in interrupted {
            self.system(tools::TASK_UPDATE, json!({ "task": task, "gates": gates }));
        }
    }

    fn tick(self: &Arc<Self>) {
        let policy_paused = self.engine.read(|s| s.policy.paused);
        self.book().policy_paused = policy_paused;
        self.apply_system_answers();
        self.release_resumed();
        self.sweep_dropped();
        self.enforce_budgets();
        self.watch();
        if self.git() {
            self.maybe_adopt_checks();
        }
        self.maybe_propose_plans();
        self.maybe_deliver();
        // Les revues continuent même quand les lancements sont suspendus.
        if self.git() {
            self.advance_reviews();
        }
        if self.paused() {
            return;
        }
        self.maybe_follow_roadmap();
        self.maybe_stop_autopilot();
        self.maybe_start_manager();
        if self.git() {
            self.maybe_start_sessions();
        }
    }

    /// Réglage « Enchaîner la feuille de route » : quand rien n'est en cours,
    /// Atlas Editor ouvre l'intention de la prochaine étape « Maintenant » jamais
    /// commencée. Le manager la planifie ; l'humain lance son premier plan.
    fn maybe_follow_roadmap(&self) {
        let piloting = self.engine.read(|s| s.autopilot.is_some());
        let next = self.engine.read(|s| if piloting { autopilot::next(s).cloned() } else { next_roadmap_start(s).cloned() });
        let Some(next) = next else { return };
        if self.quota(self.manager_provider()) != QuotaGate::Open {
            return;
        }
        let text = rm::intent_text(&next);
        let Some(out) = self.system(tools::INTENT_SUBMIT, json!({ "text": text, "milestone": next.id })) else { return };
        let intent = out["intent"].as_str().unwrap_or("une intention");
        if piloting {
            self.notice(format!(
                "Pilote automatique : {intent} ouverte pour le jalon {} « {} ». Son plan partira seul s’il tient sous le plafond de l’intention.",
                next.id, next.title
            ));
        } else {
            self.notice(format!("Feuille de route : {intent} ouverte pour le jalon {} « {} », le prochain de « Maintenant ». Tu lanceras son plan.", next.id, next.title));
        }
    }

    /// Le pilote automatique s'arrête de lui-même : budget atteint, heure
    /// d'arrêt passée, plus rien de prêt.
    fn maybe_stop_autopilot(&self) {
        let rates = self.rates();
        let Some(reason) = self.engine.read(|s| autopilot::stop_reason(s, now_ms(), &rates)) else { return };
        if self.system(tools::AUTOPILOT, json!({ "action": "stop", "reason": reason })).is_some() {
            self.notice(format!("Pilote automatique arrêté : {reason}. Les intentions en cours continuent sous leur plafond ; les livraisons t’attendent."));
        }
    }

    /// Applique les réponses de l'humain aux décisions posées par Atlas Editor.
    fn apply_system_answers(self: &Arc<Self>) {
        let answered: Vec<(DecisionId, String, Option<String>)> = {
            let handled = self.book().handled.clone();
            self.engine.read(|s| {
                s.decisions
                    .values()
                    .filter(|d| d.requested_by == Actor::System && !handled.contains(&d.id))
                    .filter_map(|d| d.resolution.as_ref().map(|r| (d.id, r.answer.clone(), r.note.clone())))
                    .collect()
            })
        };
        for (id, answer, note) in answered {
            self.book().handled.insert(id);
            let Some((verb, target)) = answer.split_once('/') else { continue };
            if target == DATA_TARGET {
                if verb == "untrack" {
                    tokio::spawn(self.clone().untrack_data_dir());
                }
                continue;
            }
            if target == CHECKS_TARGET {
                // L'humain accepte exactement les commandes qu'on lui a montrées.
                let input = match verb {
                    "use" => self.engine.read(|s| {
                        let facts = s.decisions.get(&id).map(|d| d.facts.clone()).unwrap_or_default();
                        let pick = |label: &str| facts.iter().find(|f| f.label == label).map(|f| f.text.clone());
                        json!({ "build": pick("Build"), "tests": pick("Tests"), "format": pick("Format") })
                    }),
                    _ => json!({}),
                };
                self.system(tools::CHECKS_SET, input);
                continue;
            }
            if let Ok(intent) = target.parse::<IntentId>() {
                match verb {
                    // Le fil est remis au manager depuis sa dernière réponse.
                    "retry" => {
                        let upto = self.engine.read(|s| s.intents.get(&intent).map(Intent::after_last_reply));
                        if let Some(upto) = upto {
                            let _ = self.engine.record(vec![EventKind::IntentRead { intent, upto }]);
                        }
                    }
                    "drop" => {
                        self.system(tools::INTENT_UPDATE, json!({ "intent": intent, "status": "dropped" }));
                    }
                    "launch" => {
                        self.system(tools::PLAN_LAUNCH, json!({ "intent": intent }));
                    }
                    // Plafond atteint : relevé de moitié, les sessions reprennent.
                    "more" => {
                        let cap = self.engine.read(|s| budget::cap(s, intent));
                        let raised = (u16::from(cap) * 3).div_ceil(2).min(u16::from(budget::MAX_CAP)) as u8;
                        self.system(tools::INTENT_BUDGET, json!({ "intent": intent, "cap": raised.max(cap) }));
                        self.notice(format!("{intent} : plafond relevé à {} à ta demande, les sessions reprennent.", budget::cap_label(raised.max(cap))));
                    }
                    // Plafond atteint : ce qui reste est laissé, l'intention se livre avec ce qui est fait.
                    "deliver" => self.deliver_what_is_done(intent),
                    "accept" => {
                        self.system(tools::INTENT_UPDATE, json!({ "intent": intent, "status": "done" }));
                        // Une livraison validée qui remplit tous les critères de son jalon l'atteint.
                        let reached = self.engine.read(|s| {
                            s.intents.get(&intent).and_then(|i| i.milestone).and_then(|m| s.milestone(m)).filter(|m| m.status == MilestoneStatus::Active && m.criteria_met()).map(|m| m.id)
                        });
                        if let Some(m) = reached {
                            let reason = format!("Livré par {intent}, tous ses critères atteints");
                            self.system(tools::ROADMAP_UPDATE, json!({ "milestone": m, "status": "reached", "reason": reason }));
                        }
                    }
                    "revert" => {
                        tokio::spawn(self.clone().revert_intent(intent));
                    }
                    _ => {}
                }
            } else if let Ok(task) = target.parse::<TaskId>() {
                match verb {
                    "more" => {
                        let half = self.engine.read(|s| s.tasks.get(&task).map_or(0, |t| t.budget / 2));
                        self.book().held_tasks.remove(&task);
                        self.system(
                            tools::TASK_UPDATE,
                            json!({ "task": task, "budget_add": half, "clear_flag": true, "release_agent": true, "stage": "ready", "activity": "Budget relevé de 50 % : reprise" }),
                        );
                    }
                    "retry" => {
                        let mut book = self.book();
                        book.held_tasks.remove(&task);
                        book.conversations.remove(&task);
                        book.fresh.insert(task);
                        drop(book);
                        self.system(
                            tools::TASK_UPDATE,
                            json!({ "task": task, "clear_flag": true, "release_agent": true, "stage": "ready", "activity": "Relancée à ta demande" }),
                        );
                    }
                    // Rien à faire : la tâche est close, sa place se libère.
                    "close" => {
                        self.book().held_tasks.remove(&task);
                        self.system(tools::TASK_UPDATE, json!({ "task": task, "close": "Déjà fait : rien à changer (close par toi)" }));
                    }
                    "stop" => {
                        self.book().held_tasks.insert(task);
                        self.system(tools::TASK_UPDATE, json!({ "task": task, "release_agent": true, "activity": "Arrêtée à ta demande" }));
                    }
                    // Revue : l'humain approuve, Atlas Editor fusionne.
                    "approve" => {
                        self.system(
                            tools::TASK_UPDATE,
                            json!({
                                "task": task,
                                "stage": "approved",
                                "gates": [{ "gate": "review", "state": "passed" }, { "gate": "approval", "state": "passed" }],
                                "activity": "Approuvée par toi"
                            }),
                        );
                        self.start_merge(task);
                    }
                    // Revue : l'humain demande des changements ; la session reprend avec son retour.
                    "changes" => {
                        let why = note.unwrap_or_else(|| "sans précision".to_owned());
                        let mut book = self.book();
                        book.held_tasks.remove(&task);
                        book.review_skipped.remove(&task);
                        drop(book);
                        self.system(
                            tools::TASK_UPDATE,
                            json!({
                                "task": task,
                                "stage": "ready",
                                "release_agent": true,
                                "clear_flag": true,
                                // La prochaine version sera relue à nouveau.
                                "gates": [{ "gate": "review", "state": "pending" }],
                                "activity": truncate(&format!("Changements demandés : {why}"), 240)
                            }),
                        );
                    }
                    // Conflit : une session intègre la branche principale et résout.
                    "rework" => {
                        let mut book = self.book();
                        book.held_tasks.remove(&task);
                        book.review_skipped.remove(&task);
                        drop(book);
                        self.system(
                            tools::TASK_UPDATE,
                            json!({
                                "task": task,
                                "stage": "ready",
                                "release_agent": true,
                                "clear_flag": true,
                                "gates": [{ "gate": "merge", "state": "pending" }, { "gate": "review", "state": "pending" }],
                                "activity": "À reprendre : intégrer la branche principale et résoudre les conflits"
                            }),
                        );
                    }
                    "merge" => self.start_merge(task),
                    // La branche principale cassée après une fusion.
                    "revert" => {
                        let this = self.clone();
                        tokio::spawn(async move { this.revert_merge(task).await });
                    }
                    "keep" => {
                        let root = self.engine.root().to_path_buf();
                        let _ = std::thread::spawn(move || git::cleanup_task(&root, task));
                        self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": "Fusion gardée : tu répares la branche principale" }));
                        self.merge_waiting();
                    }
                    _ => {}
                }
            }
        }
    }

    /// Adopte une fois les commandes de vérification devinées dans le dépôt,
    /// et le dit dans le fil « Atelier » : l'humain les change dans les Réglages.
    fn maybe_adopt_checks(&self) {
        // Des vérifications choisies rendent l'ancienne question sans objet.
        let stale: Vec<DecisionId> = self.engine.read(|s| {
            if s.checks.is_none() {
                return Vec::new();
            }
            s.open_decisions().filter(|d| d.actions.iter().any(|a| a.id == action_id("use", CHECKS_TARGET))).map(|d| d.id).collect()
        });
        for id in stale {
            self.engine.expire(id, "Remplacée par les vérifications du projet.");
        }
        {
            let mut book = self.book();
            if book.checks_probed {
                return;
            }
            book.checks_probed = true;
        }
        if self.engine.read(|s| s.checks.is_some()) {
            return;
        }
        let detected = check_runner::detect_in(self.engine.root());
        if detected.is_empty() {
            return;
        }
        let list: Vec<&str> = detected.commands().iter().map(|(_, c)| *c).collect();
        let input = json!({ "build": detected.build, "tests": detected.tests, "format": detected.format });
        if self.system(tools::CHECKS_SET, input).is_some() {
            self.notice(format!(
                "Vérifications adoptées d’après le dépôt : {}. Atlas Editor les lance sur la branche de chaque tâche avant sa relecture ; tu peux les changer dans les Réglages.",
                list.join(" · ")
            ));
        }
    }

    /// Le plan proposé d'une intention attend que l'humain le lance : une
    /// décision par version du plan ; celles d'un plan remplacé, lancé ou
    /// abandonné sont closes.
    fn maybe_propose_plans(&self) {
        let busy = self.book().manager.as_ref().map(|m| m.info.target.clone());
        let rates = self.rates();
        let (asks, stale) = self.engine.read(|s| plan_proposals(s, busy.as_deref(), &rates));
        for (id, why) in stale {
            self.engine.expire(id, why);
        }
        for ask in asks {
            // Tu as déjà lancé un plan de cette intention : la suite part seule
            // (la décision reste dans le fil, répondue par le réglage).
            let intent = ask["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok());
            // Pourquoi ce plan part seul : le réglage des plans enchaînés, ou le
            // pilote automatique quand il tient dans le budget.
            let mut pilot_note = None;
            let auto: Option<(IntentId, String)> = intent.filter(|i| !self.engine.read(|s| budget::reached(s, *i))).and_then(|i| {
                self.engine.read(|s| {
                    if chains(s, i) {
                        return Some((i, "Réglage : tu as lancé le premier plan de cette intention, ses plans suivants partent seuls.".to_owned()));
                    }
                    s.autopilot?;
                    let drafts = s.proposed_tasks(i);
                    let estimate = budget::estimate(s, &drafts, &rates);
                    let spent = budget::Share::of(&budget::spent(s, i), &rates);
                    if autopilot::may_launch(s, &estimate, &spent, budget::cap(s, i), &rates) {
                        Some((i, format!("Pilote automatique : environ {} de ta semaine Claude, sous le plafond de l’intention et dans son budget.", format_percent(estimate.claude))))
                    } else {
                        pilot_note = Some(format!(
                            "Pilote automatique : le plan de {i} (environ {}) dépasserait le plafond de l’intention ou ce qui reste de son budget ; il attend que tu le lances.",
                            format_percent(estimate.claude)
                        ));
                        None
                    }
                })
            });
            if let Some(note) = pilot_note {
                self.notice(note);
            }
            let chained = auto.as_ref().map(|(i, _)| *i);
            // Le chien de garde : trop de plans sans toi, ou un plan qui refait du
            // travail fusionné, attendent que tu les lances.
            let guard = chained.and_then(|i| {
                self.engine.read(|s| {
                    let plans = watchdog::plans_since_human(s, i);
                    let drafts = s.proposed_tasks(i);
                    let redone = watchdog::redone(s, &drafts);
                    if plans > self.watch.plans {
                        Some(format!("{i} en est à {plans} plans depuis ton dernier message ou ta dernière réponse"))
                    } else if let Some((draft, merged)) = redone.first() {
                        Some(format!("le nouveau plan de {i} refait {merged}, déjà fusionnée ({draft})"))
                    } else {
                        None
                    }
                })
            });
            if let Some(why) = &guard {
                self.notice(format!("Chien de garde : {why}. Son plan ne part pas seul : il attend que tu le lances."));
            }
            let auto = auto.filter(|_| guard.is_none());
            let asked = self.system(tools::ASK_HUMAN, ask);
            if let Some((intent, why)) = auto {
                self.answer_now(asked, action_id("launch", intent), &why, false);
            }
        }
    }

    /// Une intention dont tout est fusionné est livrée : l'humain valide le
    /// résultat, ou écrit au manager pour une suite.
    fn maybe_deliver(self: &Arc<Self>) {
        let busy = self.book().manager.as_ref().map(|m| m.info.target.clone());
        let (ready, stale) = self.engine.read(|s| deliveries(s, busy.as_deref()));
        for (id, why) in stale {
            self.engine.expire(id, why);
        }
        for intent in ready {
            // Pas livrée tant que sa fusion n'est pas vérifiée sur la branche d'Atlas Editor.
            let (reverting, unchecked) = {
                let book = self.book();
                (book.reverting.contains(&intent), book.unchecked.clone())
            };
            if reverting || self.engine.read(|s| unchecked.iter().any(|t| s.tasks.get(t).is_some_and(|t| t.intent == intent))) {
                continue;
            }
            // Puis elle part vers le dépôt distant, et sa CI finit : le bilan en a besoin.
            if self.publication_pending(intent) {
                continue;
            }
            // Avant de te la présenter, le manager fait le bilan : une exploration
            // n'est qu'une étape, et ce qui reste à faire est planifié sans que
            // tu aies à relancer. Sans manager disponible, elle est livrée telle quelle.
            // Un jalon incomplet : le manager est relancé une fois avant qu'Atlas Editor livre.
            let bilan = self.engine.read(|s| {
                let i = s.intents.get(&intent)?;
                if needs_bilan(s, i) {
                    Some((i.clone(), bilan_note(s, i)))
                } else if needs_push(s, i) {
                    Some((i.clone(), push_note(s, i)))
                } else {
                    None
                }
            });
            if let Some((intent, note)) = bilan
                && self.quota(self.manager_provider()) == QuotaGate::Open
            {
                if self.book().manager.is_none() && !self.paused() {
                    self.start_manager(intent, Some(note));
                }
                continue;
            }
            let delivered = self.engine.read(|s| s.intents.get(&intent).is_some_and(|i| i.status == IntentStatus::Delivered));
            if !delivered && self.system(tools::INTENT_UPDATE, json!({ "intent": intent, "status": "delivered" })).is_none() {
                continue;
            }
            let ask = self.engine.read(|s| s.intents.get(&intent).map(|i| delivery_ask(s, i)));
            if let Some(ask) = ask {
                self.system(tools::ASK_HUMAN, ask);
            }
        }
    }

    /// Fait avancer chaque tâche en revue : vérifications du projet, puis
    /// relecture croisée, avec retour à la session tant qu'il y a de vrais
    /// problèmes ; enfin l'humain.
    fn advance_reviews(self: &Arc<Self>) {
        let (running, skipped, paused, reviewers) = {
            let book = self.book();
            (
                book.sessions.keys().copied().collect::<HashSet<TaskId>>(),
                book.review_skipped.clone(),
                book.paused || book.policy_paused,
                book.reviewers.len(),
            )
        };
        let cross_review = self.config.cross_review;
        let auto_merge = self.engine.read(|s| s.policy.auto_merge);
        let (candidates, checks_on): (Vec<TaskId>, bool) = self.engine.read(|s| {
            let candidates = s
                .tasks_in(Stage::Review)
                .filter(|t| !running.contains(&t.id))
                .filter(|t| s.intents.get(&t.intent).is_none_or(|i| i.status != IntentStatus::Dropped))
                .filter(|t| !s.open_decisions().any(|d| d.task == Some(t.id) && d.kind == DecisionKind::Review))
                .map(|t| t.id)
                .collect();
            (candidates, s.checks.as_ref().is_some_and(|c| !c.is_empty()))
        });
        if candidates.is_empty() {
            return;
        }
        // Le commit à vérifier : le dernier de la branche de chaque tâche.
        let root = self.engine.root().to_path_buf();
        let heads: BTreeMap<TaskId, Option<String>> =
            candidates.iter().map(|id| (*id, if checks_on { git::branch_head(&root, *id) } else { None })).collect();
        let steps: Vec<(Task, ReviewStep)> = self.engine.read(|s| {
            candidates
                .iter()
                .filter_map(|id| s.tasks.get(id))
                .map(|t| {
                    let head = heads.get(&t.id).cloned().flatten();
                    (t.clone(), review_step(s, t, cross_review, skipped.contains_key(&t.id), head.as_deref(), auto_merge))
                })
                .collect()
        });
        let mut free = MAX_REVIEWERS.saturating_sub(reviewers);
        let reviewer = self.reviewer_provider();
        let mut gate: Option<QuotaGate> = None;
        for (task, step) in steps {
            match step {
                ReviewStep::Wait => {}
                ReviewStep::RunChecks => {
                    // Sans emplacement libre, les vérifications attendent qu'il s'en
                    // libère un (une fusion le rend) : ce n'est pas un échec.
                    if !paused && !self.book().checking.contains(&task.id) && self.has_room(task.id) {
                        self.start_checks(task);
                    }
                }
                ReviewStep::SendBackChecks => {
                    let failed: Vec<Value> = [GateKind::Build, GateKind::Tests, GateKind::Format]
                        .into_iter()
                        .filter(|g| task.gates.get(*g) == GateState::Failed)
                        .map(|g| json!({ "gate": g, "state": "pending" }))
                        .collect();
                    self.system(
                        tools::TASK_UPDATE,
                        json!({
                            "task": task.id,
                            "stage": "ready",
                            "release_agent": true,
                            // Ce que la session avait signalé (bloquée…) ne tient plus : elle reprend.
                            "clear_flag": true,
                            "gates": failed,
                            "activity": "Les vérifications du projet échouent : la session reprend avec leur sortie"
                        }),
                    );
                }
                ReviewStep::StartReview => {
                    if paused || free == 0 || self.book().reviewers.contains_key(&task.id) {
                        continue;
                    }
                    // Son outil manque : tu relis sans lui, et tu sais pourquoi.
                    let missing = self.book().missing_cli.get(&reviewer).cloned();
                    if let Some(why) = missing {
                        self.book().review_skipped.insert(task.id, format!("{why} : pas de relecture croisée. {}", crate::clis::install_hint(reviewer)));
                        self.engine.poke();
                        continue;
                    }
                    // Le relecteur tourne sur l'abonnement de son fournisseur.
                    let gate = gate.get_or_insert_with(|| self.quota(reviewer));
                    match gate {
                        QuotaGate::Open => {
                            free -= 1;
                            self.start_reviewer(task);
                        }
                        QuotaGate::Hold => {
                            // Son abonnement en pause : tu relis sans le relecteur.
                            self.book().review_skipped.insert(
                                task.id,
                                format!("{} est en pause (limite atteinte ou seuil de tes réglages)", reviewer.label()),
                            );
                            self.engine.poke();
                        }
                    }
                }
                ReviewStep::SendBack => {
                    self.system(
                        tools::TASK_UPDATE,
                        json!({
                            "task": task.id,
                            "stage": "ready",
                            "release_agent": true,
                            "clear_flag": true,
                            "gates": [{ "gate": "review", "state": "pending" }],
                            "activity": "Le relecteur demande des changements : la session reprend avec ses remarques"
                        }),
                    );
                }
                ReviewStep::AskHuman => {
                    let skipped = skipped.get(&task.id).cloned();
                    self.ask_review(&task, skipped);
                }
                // Vérifiée et approuvée par le relecteur : les réglages la fusionnent.
                ReviewStep::Merge => {
                    self.system(
                        tools::TASK_UPDATE,
                        json!({
                            "task": task.id,
                            "stage": "approved",
                            "gates": [{ "gate": "review", "state": "passed" }, { "gate": "approval", "state": "passed" }],
                            "activity": "Vérifiée et approuvée par le relecteur : fusion automatique"
                        }),
                    );
                    self.start_merge(task.id);
                }
            }
        }
    }

    /// La décision « Revue à faire » : l'humain relit, avec l'avis du relecteur.
    fn ask_review(&self, task: &Task, skipped: Option<String>) {
        let root = self.engine.root().to_path_buf();
        {
            let changes = match git::task_diff(&root, task.id) {
                Ok(files) => DiffStats::of(&files).label(),
                Err(e) => e,
            };
            let mut facts = vec![
                json!({ "label": "Changements", "text": changes }),
                json!({ "label": "Branche", "text": git::task_branch(task.id) }),
            ];
            if let Some(agent) = &task.agent {
                facts.push(json!({ "label": "Session", "text": format!("{agent} · {}", task.budget_label()) }));
            }
            let (latest, rounds) = self.engine.read(|s| (latest_review(s, task.id).cloned(), review_rounds(s, task.id)));
            let review = match (latest, skipped) {
                (Some(r), _) if r.verdict == Verdict::Approve => Some(format!("Approuvée par {} : {}", r.by, r.summary)),
                (Some(r), _) => Some(format!(
                    "{} demande encore des changements après {rounds} tour(s) ; à toi de trancher. {}",
                    r.by,
                    r.feedback()
                )),
                (None, Some(why)) => Some(format!("Pas faite : {why}")),
                (None, None) => None,
            };
            let checks = self.engine.read(|s| {
                s.checks.as_ref().filter(|c| !c.is_empty())?;
                let run = s.check_runs.get(&task.id)?.last()?;
                Some(if run.passed() {
                    run.summary()
                } else {
                    format!("{} après {} tour(s) ; à toi de trancher", run.summary(), check_rounds(s, task.id))
                })
            });
            if let Some(text) = checks {
                facts.push(json!({ "label": "Vérifications", "text": text }));
            }
            if let Some(text) = review {
                facts.push(json!({ "label": "Relecture", "text": truncate(&text, 600) }));
            }
            self.system(
                tools::ASK_HUMAN,
                json!({
                    "kind": "review",
                    "title": format!("{} est prête à relire : {}", task.id, task.title),
                    "task": task.id,
                    "body": task.report().unwrap_or_default(),
                    "facts": facts,
                    "actions": [
                        { "id": action_id("approve", task.id), "label": "Approuver et fusionner", "key": "A", "variant": "primary" },
                        { "id": action_id("changes", task.id), "label": "Demander des changements", "key": "C", "variant": "secondary" }
                    ]
                }),
            );
        }
    }

    fn start_checks(self: &Arc<Self>, task: Task) {
        let checks = self.engine.read(|s| s.checks.clone()).unwrap_or_default();
        if checks.is_empty() {
            return;
        }
        self.book().checking.insert(task.id);
        let gates: Vec<Value> = checks.commands().iter().map(|(g, _)| json!({ "gate": g, "state": "running" })).collect();
        self.system(tools::TASK_UPDATE, json!({ "task": task.id, "gates": gates }));
        let this = self.clone();
        tokio::spawn(async move { this.run_checks(task, checks).await });
    }

    /// Lance les vérifications sur le dernier commit de la branche, dans le
    /// worktree de la tâche, puis met ses barrières à jour.
    async fn run_checks(self: Arc<Self>, task: Task, checks: Checks) {
        let _turn = self.checking.lock().await;
        self.book().checks_now = Some(task.id);
        let root = self.engine.root().to_path_buf();
        let head = {
            let root = root.clone();
            let id = task.id;
            tokio::task::spawn_blocking(move || git::branch_head(&root, id)).await.ok().flatten()
        };
        let run = match head {
            None => None,
            Some(commit) => Some(match self.workdir(task.id).await {
                Ok(dir) => {
                    let log = log_path(&root, &format!("checks-{}", task.id)).with_extension("log");
                    // Les crates touchées par la branche, d'après ses manifestes.
                    let scope = {
                        let (root, dir, id) = (root.clone(), dir.clone(), task.id);
                        tokio::task::spawn_blocking(move || {
                            let changed = git::changed_files(&root, id).unwrap_or_default();
                            zyvro_core::checks::Scope::of(&changed, |d| std::fs::read_to_string(dir.join(d).join("Cargo.toml")).ok())
                        })
                        .await
                        .unwrap_or(zyvro_core::checks::Scope::Workspace)
                    };
                    check_runner::run(&dir, commit, &checks, &scope, &log, self.config.check_timeout).await
                }
                Err(e) => CheckRun {
                    commit,
                    dirty: false,
                    results: checks
                        .commands()
                        .iter()
                        .map(|(gate, cmd)| zyvro_core::checks::CheckResult {
                            gate: *gate,
                            command: (*cmd).to_owned(),
                            status: zyvro_core::checks::CheckStatus::Failed,
                            duration_ms: 0,
                            output: format!("l’emplacement de travail n’a pas pu être préparé : {e}"),
                        })
                        .collect(),
                    at: now_ms(),
                },
            }),
        };
        let gates: Vec<Value> = checks
            .commands()
            .iter()
            .map(|(g, _)| json!({ "gate": g, "state": run.as_ref().map_or(GateState::Pending, |r| r.gate_state(*g)) }))
            .collect();
        if let Some(run) = run {
            let _ = self.engine.record(vec![EventKind::ChecksRan { task: task.id, run }]);
        }
        self.system(tools::TASK_UPDATE, json!({ "task": task.id, "gates": gates }));
        {
            let mut book = self.book();
            book.checking.remove(&task.id);
            if book.checks_now == Some(task.id) {
                book.checks_now = None;
            }
        }
        self.engine.poke();
    }

    fn start_reviewer(self: &Arc<Self>, task: Task) {
        let (stop_tx, stop_rx) = oneshot::channel();
        let effort = self.engine.read(|s| reviewer_effort(s, &task));
        let provider = self.reviewer_provider();
        let choice = Some(match provider {
            Provider::Claude => format!("{} · effort {}", self.capped_model(&self.config.reviewer_model), effort.label()),
            Provider::Codex => format!("Codex · effort {}", effort.label()),
        });
        self.book().reviewers.insert(
            task.id,
            Running {
                info: AgentInfo {
                    kind: AgentKind::Reviewer,
                    provider,
                    choice,
                    name: reviewer_name(task.id),
                    target: task.id.to_string(),
                    title: task.title.clone(),
                    started_at: now_ms(),
                    tokens: 0,
                    steps: Vec::new(),
                    last_output: now_ms(),
                },
                stop: Some(stop_tx),
            },
        );
        self.system(
            tools::TASK_UPDATE,
            // Sans toucher à l'activité : c'est le compte rendu de la session.
            json!({ "task": task.id, "gates": [{ "gate": "review", "state": "running" }] }),
        );
        let this = self.clone();
        tokio::spawn(async move { this.run_reviewer(task, effort, stop_rx).await });
    }

    /// Un relecteur (Codex ou Claude Code, selon les réglages), en lecture seule
    /// dans le worktree de la tâche, qui rend son verdict par `zyvro_review_submit`.
    async fn run_reviewer(self: Arc<Self>, task: Task, effort: Effort, stop: oneshot::Receiver<()>) {
        let started_at = now_ms();
        let name = reviewer_name(task.id);
        let root = self.engine.root().to_path_buf();
        let found = {
            let (root, id) = (root.clone(), task.id);
            tokio::task::spawn_blocking(move || git::task_dir(&root, id)).await.ok().flatten()
        };
        let workdir = found.unwrap_or_else(|| root.clone());
        let diff = {
            let root = root.clone();
            let id = task.id;
            tokio::task::spawn_blocking(move || git::task_diff_text(&root, id))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        };
        let outcome = match diff {
            Err(e) => Outcome { error: Some(format!("le diff de la branche n’a pas pu être lu ({e})")), ..Outcome::default() },
            Ok(diff) => {
                let previous = self.engine.read(|s| latest_review(s, task.id).filter(|r| r.verdict == Verdict::Changes).cloned());
                let checked = self.engine.read(|s| s.check_runs.get(&task.id).and_then(|v| v.last()).filter(|r| r.passed()).cloned());
                let knowledge = self.engine.read(|s| knowledge_section(s, &format!("{} {}", task.title, task.brief), 4));
                let prompt = reviewer_prompt(&task, &diff, previous.as_ref(), checked.as_ref(), &knowledge);
                let token = self.mcp.grant(Actor::Agent(name.clone()));
                let log = log_path(&root, &format!("review-{}", task.id));
                let provider = self.reviewer_provider();
                let outcome = self
                    .run_reader(provider, AgentKind::Reviewer, Some(task.id), effort, &workdir, &token, &format!("review-{}", task.id), prompt, &log, stop)
                    .await;
                self.mcp.revoke(&token);
                if outcome.error.is_none() {
                    self.record_run(Run {
                        provider,
                        role: RunRole::Reviewer,
                        agent: name.clone(),
                        task: Some(task.id.to_string()),
                        intent: Some(task.intent.to_string()),
                        model: outcome.model.clone(),
                        effort: Some(effort),
                        started_at,
                        ended_at: now_ms(),
                        tokens: outcome.usage.unwrap_or_default(),
                        cost_cents: outcome.cost_usd.map(|usd| (usd * 100.0).round() as u64),
                        turns: outcome.turns,
                        outcome: outcome.run_outcome(),
                    });
                }
                outcome
            }
        };

        let submitted = self.engine.read(|s| latest_review(s, task.id).is_some_and(|r| r.by == name && r.at >= started_at));
        if !submitted && !outcome.stopped {
            // Sans verdict, l'humain relit seul ; on lui dit pourquoi.
            let why = outcome.error.or(outcome.last_message).unwrap_or_else(|| "le relecteur n’a pas rendu de verdict".to_owned());
            self.book().review_skipped.insert(task.id, truncate(&why, 300));
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task.id, "gates": [{ "gate": "review", "state": "pending" }] }),
            );
        }
        self.book().reviewers.remove(&task.id);
        self.engine.poke();
        if self.reviewer_provider() == Provider::Codex {
            tokio::spawn(self.clone().read_codex_limits());
        }
    }

    fn start_merge(self: &Arc<Self>, task: TaskId) {
        let this = self.clone();
        tokio::spawn(async move { this.run_merge(task).await });
    }

    /// La branche principale ne passe plus ses vérifications et l'humain n'a
    /// pas encore répondu : rien d'autre n'y est fusionné.
    fn main_broken(&self) -> bool {
        self.engine.read(main_is_broken)
    }

    /// Les tâches approuvées qui attendaient leur fusion.
    fn merge_waiting(self: &Arc<Self>) {
        let waiting: Vec<TaskId> = self.engine.read(|s| {
            s.tasks_in(Stage::Approved)
                .filter(|t| !s.open_decisions().any(|d| d.task == Some(t.id) && d.kind == DecisionKind::Merge))
                .map(|t| t.id)
                .collect()
        });
        for task in waiting {
            self.start_merge(task);
        }
    }

    /// Après une fusion : la commande « après fusion » sur la branche qui l'a
    /// reçue, dans le dossier du projet. Réussie, la branche de la tâche est
    /// nettoyée ; en échec, elle est gardée et l'humain décide.
    async fn check_main(self: &Arc<Self>, task: TaskId, commit: String, into: String, command: String) {
        let _turn = self.checking.lock().await;
        let root = self.engine.root().to_path_buf();
        let place = git::integration_dir(&root);
        self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": format!("Vérification de {into} après la fusion") }));
        let scope = {
            let (root, place, commit) = (root.clone(), place.clone(), commit.clone());
            tokio::task::spawn_blocking(move || {
                let changed = git::merge_changed_files(&root, &commit).unwrap_or_default();
                Scope::of(&changed, |d| std::fs::read_to_string(place.join(d).join("Cargo.toml")).ok())
            })
            .await
            .unwrap_or(Scope::Workspace)
        };
        let log = log_path(&root, &format!("main-{task}")).with_extension("log");
        let result = match scope.expand(&command) {
            None => CheckResult { gate: GateKind::Merge, command: command.clone(), status: CheckStatus::Unneeded, duration_ms: 0, output: String::new() },
            Some(cmd) => check_runner::run_command(&place, GateKind::Merge, &cmd, &log, self.config.check_timeout).await,
        };
        let run = CheckRun { commit: commit.clone(), dirty: false, results: vec![result], at: now_ms() };
        let passed = run.passed();
        let summary = run.summary();
        let check = MainCheck { task, into: into.clone(), run, reverted_by: None };
        let tail = check.run.results[0].output.clone();
        let ran = check.run.results[0].command.clone();
        let _ = self.engine.record(vec![EventKind::MainChecked { check }]);
        self.unchecked().await;
        if passed {
            self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": format!("Fusionnée dans {into} ({commit}) ; {into} vérifiée") }));
            let _ = tokio::task::spawn_blocking(move || git::cleanup_task(&root, task)).await;
            self.follow_locked().await;
            return;
        }
        self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": format!("{into} ne passe plus ses vérifications après la fusion") }));
        let first = self.engine.read(|s| auto_answers(s, task, "revert") == 0);
        let asked = self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "fail",
                "title": format!("{into} ne passe plus ses vérifications après la fusion de {task}"),
                "task": task,
                "body": format!("{summary}. La branche de la tâche est gardée ; aucune autre fusion n’est faite en attendant ta réponse."),
                "facts": [
                    { "label": "Commande", "text": ran },
                    { "label": "Fusion", "text": commit },
                    { "label": "Fin de la sortie", "text": truncate(tail.trim(), 900) },
                    { "label": "Journal", "text": log.display().to_string() }
                ],
                "actions": [
                    { "id": action_id("revert", task), "label": "Revenir sur la fusion", "key": "R", "variant": "primary" },
                    { "id": action_id("keep", task), "label": "Je m’en occupe", "key": "K", "variant": "secondary" }
                ]
            }),
        );
        // Au premier échec, Atlas Editor annule lui-même, tout de suite, sous le verrou
        // des fusions : aucune autre ne passe sur une branche principale cassée.
        if first {
            let why = "Réglage : au premier échec, Atlas Editor revient sur la fusion et la session reprend sur sa branche.";
            if self.answer_now(asked, action_id("revert", task), why, true).is_some() {
                self.revert_locked(task).await;
            }
        }
    }

    /// L'humain revient sur une fusion qui a cassé la branche principale : la
    /// fusion est annulée, la session reprend sur sa branche avec la recette.
    async fn revert_merge(self: Arc<Self>, task: TaskId) {
        let guard = self.merging.lock().await;
        self.revert_locked(task).await;
        drop(guard);
    }

    /// Annule la fusion d'une tâche ; l'appelant tient le verrou des fusions.
    async fn revert_locked(self: &Arc<Self>, task: TaskId) {
        let root = self.engine.root().to_path_buf();
        // Déjà annulée : une seconde annulation rétablirait la fusion.
        let check = self.engine.read(|s| s.main_check.clone().filter(|c| c.task == task && c.reverted_by.is_none()));
        let Some(mut check) = check else { return };
        let (commit, message) = (check.run.commit.clone(), format!("Annule la fusion de {task} : {} ne passait plus ses vérifications", check.into));
        let reverted = tokio::task::spawn_blocking(move || git::revert_merge(&root, &commit, &message)).await.unwrap_or_else(|e| Err(e.to_string()));
        match reverted {
            Ok(revert) => {
                check.reverted_by = Some(revert.clone());
                let _ = self.engine.record(vec![EventKind::MainChecked { check }]);
                self.book().held_tasks.remove(&task);
                self.system(
                    tools::TASK_UPDATE,
                    json!({
                        "task": task,
                        "stage": "ready",
                        "release_agent": true,
                        "clear_flag": true,
                        "gates": [{ "gate": "merge", "state": "pending" }, { "gate": "approval", "state": "pending" }, { "gate": "review", "state": "pending" }],
                        "activity": format!("Fusion annulée ({revert}) : la session reprend sur sa branche")
                    }),
                );
                self.follow_locked().await;
            }
            Err(e) => {
                self.system(
                    tools::ASK_HUMAN,
                    json!({
                        "kind": "fail",
                        "title": format!("La fusion de {task} n’a pas pu être annulée"),
                        "task": task,
                        "body": truncate(&e, 600),
                        "actions": [{ "id": action_id("keep", task), "label": "Je m’en occupe", "key": "K", "variant": "primary" }]
                    }),
                );
            }
        }
        self.merge_waiting();
    }

    async fn run_merge(self: Arc<Self>, task: TaskId) {
        if self.main_broken() {
            self.system(tools::TASK_UPDATE, json!({ "task": task, "activity": "Fusion en attente : la branche principale ne passe plus ses vérifications" }));
            return;
        }
        let _one_at_a_time = self.merging.lock().await;
        let Some(current) = self.engine.read(|s| s.tasks.get(&task).cloned()) else { return };
        let dropped = self.engine.read(|s| s.intents.get(&current.intent).is_some_and(|i| i.status == IntentStatus::Dropped));
        if current.stage != Stage::Approved || dropped {
            return;
        }
        self.system(tools::TASK_UPDATE, json!({ "task": task, "gates": [{ "gate": "merge", "state": "running" }], "activity": "Fusion en cours" }));
        let root = self.engine.root().to_path_buf();
        let title = current.title.clone();
        let merge_root = root.clone();
        let outcome = tokio::task::spawn_blocking(move || git::merge_task(&merge_root, task, &title))
            .await
            .unwrap_or_else(|e| MergeOutcome::Failed(e.to_string()));

        let ask = |title: String, body: String, facts: Vec<Value>, rework: bool| -> Option<Value> {
            let mut actions = Vec::new();
            if rework {
                actions.push(json!({ "id": action_id("rework", task), "label": "Confier le conflit à une session", "key": "C", "variant": "primary" }));
            }
            actions.push(json!({
                "id": action_id("merge", task),
                "label": "Réessayer la fusion",
                "key": "F",
                "variant": if rework { "secondary" } else { "primary" }
            }));
            self.system(
                tools::ASK_HUMAN,
                json!({ "kind": "merge", "title": title, "task": task, "body": body, "facts": facts, "actions": actions }),
            )
        };
        let failed_gate = |activity: &str| {
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task, "gates": [{ "gate": "merge", "state": "failed" }], "activity": activity }),
            );
        };

        match outcome {
            MergeOutcome::Merged { commit, into } => {
                let after = self.engine.read(|s| s.checks.as_ref().and_then(|c| c.after_merge.clone()));
                if after.is_some() {
                    self.book().unchecked.insert(task);
                }
                self.system(
                    tools::TASK_UPDATE,
                    json!({
                        "task": task,
                        "stage": "merged",
                        "gates": [{ "gate": "merge", "state": "passed" }],
                        "activity": format!("Fusionnée dans {into} ({commit})")
                    }),
                );
                match after {
                    // Sous le verrou des fusions : la suivante attend le verdict sur main.
                    Some(command) => self.check_main(task, commit, into, command).await,
                    None => {
                        let _ = tokio::task::spawn_blocking(move || git::cleanup_task(&root, task)).await;
                        self.follow_locked().await;
                    }
                }
            }
            MergeOutcome::Conflict { files, into } => {
                failed_gate(&format!("Conflit avec {into}"));
                let first = self.engine.read(|s| auto_answers(s, task, "rework") == 0);
                let asked = ask(
                    format!("{task} entre en conflit avec {into}"),
                    "La fusion a été annulée : rien n’a changé dans le projet. Une session peut intégrer la branche principale dans la sienne et résoudre les conflits.".to_owned(),
                    vec![json!({ "label": "Fichiers en conflit", "text": files.join(", ") })],
                    true,
                );
                if first {
                    self.answer_now(asked, action_id("rework", task), "Réglage : un premier conflit est confié à la session, qui intègre la branche principale.", false);
                }
            }
            MergeOutcome::Dirty { into } => {
                failed_gate(&format!("{into} a des modifications non commitées"));
                ask(
                    format!("{into} a des modifications non commitées"),
                    format!("Atlas Editor ne fusionne {task} que dans une branche propre. Committe ou mets de côté tes modifications dans le projet, puis réessaie."),
                    Vec::new(),
                    false,
                );
            }
            MergeOutcome::Detached => {
                failed_gate("Le projet n’est sur aucune branche");
                ask(
                    "Le projet n’est sur aucune branche".to_owned(),
                    format!("Place le projet sur la branche qui doit recevoir {task} (git switch main, par exemple), puis réessaie."),
                    Vec::new(),
                    false,
                );
            }
            MergeOutcome::Missing => {
                failed_gate("Branche introuvable");
                ask(
                    format!("La branche de {task} est introuvable"),
                    format!("{} n’existe plus : elle a peut-être déjà été fusionnée ou supprimée à la main.", git::task_branch(task)),
                    Vec::new(),
                    false,
                );
            }
            MergeOutcome::Failed(error) => {
                failed_gate("La fusion a échoué");
                ask(format!("La fusion de {task} a échoué"), truncate(&error, 500), Vec::new(), false);
            }
        }
    }

    /// L'agent qui tient le rôle de manager, d'après les réglages du projet.
    fn manager_provider(&self) -> Provider {
        self.engine.read(|s| s.policy.manager)
    }

    /// Un modèle Claude configuré, ramené sous le plafond des réglages s'il le dépasse.
    fn capped_model(&self, name: &str) -> String {
        let max = self.engine.read(|s| s.policy.max_model);
        match ModelTier::from_name(name) {
            Some(tier) if tier > max => max.cli().to_owned(),
            _ => name.to_owned(),
        }
    }

    /// L'agent qui fait la relecture croisée, d'après les réglages du projet.
    fn reviewer_provider(&self) -> Provider {
        self.engine.read(|s| s.policy.reviewer)
    }

    fn maybe_start_manager(self: &Arc<Self>) {
        if self.book().manager.is_some() {
            return;
        }
        let Some(intent) = self.engine.read(|s| s.intents.values().find(|i| i.awaits_manager() && !awaits_other_answers(s, i)).cloned()) else { return };
        // Son outil manque : le fil le dit, plutôt qu'un échec à chaque message.
        let provider = self.manager_provider();
        if self.book().missing_cli.contains_key(&provider) {
            return;
        }
        // Le manager tourne sur l'abonnement de son fournisseur : même règle que les sessions.
        if self.quota(self.manager_provider()) != QuotaGate::Open {
            return;
        }
        self.start_manager(intent, None);
    }

    /// Un tour du manager sur une intention ; `task_note` : ce qu'Atlas Editor lui
    /// demande en plus de répondre au fil (le bilan d'une intention finie).
    fn start_manager(self: &Arc<Self>, intent: Intent, task_note: Option<String>) {
        // Le fil lui est remis jusqu'ici ; ce que l'humain écrira pendant son
        // tour lui arrivera au suivant.
        let _ = self.engine.record(vec![EventKind::IntentRead { intent: intent.id, upto: intent.messages.len() }]);
        // Ses questions encore ouvertes sur ce fil : tu y as peut-être répondu
        // en écrivant ; il relit le fil et les repose si elles bloquent encore.
        let asked: Vec<DecisionId> = self.engine.read(|s| {
            s.open_decisions()
                .filter(|d| d.requested_by == Actor::Manager && d.intent == Some(intent.id) && d.kind == DecisionKind::Question)
                .map(|d| d.id)
                .collect()
        });
        for id in asked {
            self.engine.expire(id, "Le fil a repris : le manager relit tes messages et repose la question si elle bloque encore.");
        }
        // Planifier une intention neuve, ou faire le bilan de ce qui est livré,
        // demande plus de réflexion que répondre dans un fil déjà lancé.
        let deep = intent.tasks.is_empty() || task_note.is_some();
        let effort = (if deep { Effort::Xhigh } else { Effort::High }).min(self.engine.read(|s| s.policy.max_effort));
        let provider = self.manager_provider();
        let choice = Some(match provider {
            Provider::Claude => format!("{} · effort {}", self.capped_model(&self.config.manager_model), effort.label()),
            Provider::Codex => format!("Codex · effort {}", effort.label()),
        });
        let (stop_tx, stop_rx) = oneshot::channel();
        self.book().manager = Some(Running {
            info: AgentInfo {
                kind: AgentKind::Manager,
                provider,
                choice,
                name: "Manager".into(),
                target: intent.id.to_string(),
                title: intent.title(),
                started_at: now_ms(),
                tokens: 0,
                steps: Vec::new(),
                last_output: now_ms(),
            },
            stop: Some(stop_tx),
        });
        self.engine.poke();
        let rates = self.rates();
        let budget_line = self.engine.read(|s| {
            let st = budget::standing(s, intent.id, (0, 0), &rates)?;
            Some(format!(
                "Budget de cette intention : {} consommé sur un plafond de {} fixé par l’humain. Au plafond, plus aucune session ne part pour elle : propose des tâches à la mesure de ce qui reste, l’essentiel d’abord.",
                format_percent(st.spent.claude),
                budget::cap_label(st.cap)
            ))
        });
        let pilot_line = self.engine.read(|s| s.autopilot.is_some()).then(|| {
            "Le pilote automatique tourne : l’humain est absent. Ne lui pose une question que si elle bloque vraiment le travail ; sinon choisis l’option la plus prudente et réversible, dis-la dans ta réponse, et avance. Garde les plans courts : le pilote s’arrête à son budget.".to_owned()
        });
        let budget_line = match (budget_line, pilot_line) {
            (Some(a), Some(b)) => Some(format!("{a}

{b}")),
            (a, b) => a.or(b),
        };
        let limits = match (self.limits_note(), budget_line) {
            (Some(a), Some(b)) => Some(format!("{a}\n\n{b}")),
            (a, b) => a.or(b),
        };
        let note = match (task_note, limits) {
            (Some(a), Some(b)) => Some(format!("{a}

{b}")),
            (a, b) => a.or(b),
        };
        let this = self.clone();
        tokio::spawn(async move { this.run_manager(intent, note, effort, stop_rx).await });
    }

    fn maybe_start_sessions(self: &Arc<Self>) {
        // Le réglage, et pas plus que la mémoire libre ne le permet.
        let (max, room) = (self.max_sessions(), memory::sessions_room(memory::available_mb()));
        let candidates: Vec<Task> = {
            let book = self.book();
            let free = max.saturating_sub(book.sessions.len()).min(room);
            if free == 0 {
                return;
            }
            let busy: HashSet<TaskId> = book.sessions.keys().copied().chain(book.held_tasks.iter().copied()).collect();
            drop(book);
            let ready: Vec<Task> = self.engine.read(|s| s.tasks.values().filter(|t| !busy.contains(&t.id) && startable(s, t)).cloned().collect());
            if ready.is_empty() {
                return;
            }
            let root = self.engine.root().to_path_buf();
            let alive = self.engine.read(alive_tasks);
            let holding: HashSet<TaskId> = git::slots(&root).into_iter().filter_map(|(_, _, t)| t).filter(|t| alive.contains(t)).collect();
            let has_own = |t: TaskId| git::worktree_dir(&root, t).join(".git").exists();
            let slots = self.slots();
            self.engine.read(|s| pick_sessions(s, ready, &holding, &has_own, slots, free))
        };
        if candidates.is_empty() || !self.claude_allows_sessions() {
            return;
        }
        for task in candidates {
            let (stop_tx, stop_rx) = oneshot::channel();
            let name = session_name(task.id);
            self.book().sessions.insert(
                task.id,
                Running {
                    info: AgentInfo {
                        kind: AgentKind::Session,
                        provider: Provider::Claude,
                        choice: Some(self.engine.read(|s| models::for_session(s, s.tasks.get(&task.id).unwrap_or(&task))).label()),
                        name: name.clone(),
                        target: task.id.to_string(),
                        title: task.title.clone(),
                        started_at: now_ms(),
                        tokens: 0,
                        steps: Vec::new(),
                        last_output: now_ms(),
                    },
                    stop: Some(stop_tx),
                },
            );
            // Réservée tout de suite, pour que le prochain passage ne la relance
            // pas ; ce qu'elle va changer devra être vérifié et relu à nouveau.
            let reset: Vec<Value> = self.engine.read(|s| {
                let mut gates: Vec<GateKind> = s.checks.as_ref().map_or_else(Vec::new, |c| c.commands().iter().map(|(g, _)| *g).collect());
                gates.push(GateKind::Review);
                gates.into_iter().map(|g| json!({ "gate": g, "state": "pending" })).collect()
            });
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task.id, "stage": "running", "agent": name, "gates": reset, "activity": "Session lancée" }),
            );
            let this = self.clone();
            tokio::spawn(async move { this.run_session(task, stop_rx).await });
        }
    }

    /// L'agent vient d'écrire une ligne : il est vivant.
    fn touch(&self, kind: AgentKind, task: Option<TaskId>) {
        let mut book = self.book();
        let running = match (kind, task) {
            (AgentKind::Manager, _) => book.manager.as_mut(),
            (AgentKind::Session, Some(task)) => book.sessions.get_mut(&task),
            (AgentKind::Reviewer, Some(task)) => book.reviewers.get_mut(&task),
            _ => None,
        };
        if let Some(running) = running {
            running.info.last_output = now_ms();
        }
    }

    fn add_tokens(&self, kind: AgentKind, task: Option<TaskId>, tokens: u64) {
        let mut book = self.book();
        let running = match (kind, task) {
            (AgentKind::Manager, _) => book.manager.as_mut(),
            (AgentKind::Session, Some(task)) => book.sessions.get_mut(&task),
            (AgentKind::Reviewer, Some(task)) => book.reviewers.get_mut(&task),
            _ => None,
        };
        if let Some(running) = running {
            running.info.tokens += tokens;
        }
    }

    /// Ce que l'agent vient de faire, pour le suivi en direct (en mémoire seulement).
    fn note_steps(&self, kind: AgentKind, task: Option<TaskId>, steps: Vec<String>) {
        if steps.is_empty() {
            return;
        }
        {
            let mut book = self.book();
            let running = match (kind, task) {
                (AgentKind::Manager, _) => book.manager.as_mut(),
                (AgentKind::Session, Some(task)) => book.sessions.get_mut(&task),
                (AgentKind::Reviewer, Some(task)) => book.reviewers.get_mut(&task),
                _ => None,
            };
            let Some(running) = running else { return };
            let at = now_ms();
            let list = &mut running.info.steps;
            list.extend(steps.into_iter().map(|text| Step { at, text }));
            if list.len() > STEPS_KEPT {
                list.drain(..list.len() - STEPS_KEPT);
            }
        }
        self.engine.poke();
    }

    // ------------------------------------------------------------ manager

    async fn run_manager(self: Arc<Self>, intent: Intent, note: Option<String>, effort: Effort, stop: oneshot::Receiver<()>) {
        let started_at = now_ms();
        let provider = self.manager_provider();
        let token = self.mcp.grant(Actor::Manager);
        let root = self.engine.root().to_path_buf();
        // Le manager lit le code tel qu'Atlas Editor l'a fusionné : le dossier de
        // l'humain peut avoir du retard (main suit quand il est propre), et un
        // plan fait sur ce retard refait ce qui est déjà fusionné.
        let at = {
            let root = root.clone();
            tokio::task::spawn_blocking(move || {
                let dir = git::integration_dir(&root);
                if git::is_worktree(&dir) { dir } else { root }
            })
            .await
            .unwrap_or_else(|_| self.engine.root().to_path_buf())
        };
        let log = log_path(&root, &format!("manager-{}", intent.id));
        let map = self.engine.read(|s| s.project_map.clone());
        let about: String =
            intent.messages.iter().enumerate().filter(|(i, m)| Intent::asks(*i, m)).map(|(_, m)| m.text.as_str()).collect::<Vec<_>>().join("\n");
        let knowledge = self.engine.read(|s| knowledge_section(s, &about, KNOWLEDGE_GIVEN));
        let tasks = self.engine.read(|s| tasks_section(s, &intent));
        let choosing = self.engine.read(|s| models::guide(s.policy.max_model, s.policy.max_effort));
        let roadmap = self.engine.read(|s| roadmap_section(s, &intent));
        let mut prompt = manager_prompt(&intent, &tasks, note.as_deref(), map.as_ref(), &knowledge, &choosing, &roadmap);
        if !self.git() {
            prompt.push_str("\n\n");
            prompt.push_str(NO_GIT_NOTE);
        } else if let Some(up) = self.upstream_now()
            && self.engine.read(|s| s.policy.publish)
        {
            prompt.push_str("\n\n");
            prompt.push_str(&remote_note(&up));
        }
        let outcome = self.run_reader(provider, AgentKind::Manager, None, effort, &at, &token, &format!("manager-{}", intent.id), prompt, &log, stop).await;
        self.mcp.revoke(&token);
        if outcome.error.is_none() {
            self.record_run(Run {
                provider,
                role: RunRole::Manager,
                agent: "Manager".into(),
                task: None,
                intent: Some(intent.id.to_string()),
                model: outcome.model.clone(),
                effort: Some(effort),
                started_at,
                ended_at: now_ms(),
                tokens: outcome.usage.unwrap_or_default(),
                cost_cents: outcome.cost_usd.map(|usd| (usd * 100.0).round() as u64),
                turns: outcome.turns,
                outcome: outcome.run_outcome(),
            });
        }

        // Son dernier message est sa réponse dans le fil.
        let reply = outcome.last_message.clone().filter(|m| !m.trim().is_empty());
        let posted = reply.as_ref().is_some_and(|text| {
            self.engine.call(&Actor::Manager, tools::INTENT_MESSAGE, json!({ "intent": intent.id, "text": text.trim() })).is_ok()
        });
        // Arrêté avant sa réponse (Atlas Editor fermé, pas par toi) : ce que tu
        // as écrit lui revient au prochain tour au lieu de rester sans réponse.
        let halted = self.book().manager_halted.remove(&intent.id);
        if !posted && outcome.stopped && !halted {
            let _ = self.engine.record(vec![EventKind::IntentRead { intent: intent.id, upto: intent.after_last_reply() }]);
        }
        if !posted && !outcome.stopped {
            let why = match outcome.error {
                Some(e) => format!("Le manager n’a pas pu travailler : {e}"),
                None => match crate::clis::err_tail(&log, 6) {
                    Some(tail) => format!("Le manager s’est arrêté sans répondre. Ses dernières erreurs :\n{tail}"),
                    None => "Le manager s’est arrêté sans répondre.".to_owned(),
                },
            };
            let why = match crate::clis::login_hint(provider, &why) {
                Some(hint) => format!("{hint}\n\n{why}"),
                None => why,
            };
            self.system(
                tools::ASK_HUMAN,
                json!({
                    "kind": "fail",
                    "title": format!("Le manager n’a pas répondu sur {}", intent.id),
                    "intent": intent.id,
                    "body": truncate(&why, 600),
                    "facts": [
                        { "label": "Intention", "text": intent.text },
                        { "label": "Journal", "text": log.display().to_string() }
                    ],
                    "actions": [
                        { "id": action_id("retry", intent.id), "label": "Relancer le manager", "key": "E", "variant": "primary" },
                        { "id": action_id("drop", intent.id), "label": "Abandonner l’intention", "key": "X", "variant": "danger" }
                    ]
                }),
            );
        }
        self.book().manager = None;
        self.engine.poke();
        // Claude rapporte ses limites dans son flux ; celles de Codex se relisent.
        if provider == Provider::Codex {
            tokio::spawn(self.clone().read_codex_limits());
        }
    }

    /// Un agent en lecture seule (manager, relecteur) : Codex dans son bac à
    /// sable read-only, ou Claude Code avec ses seuls outils de lecture (tout
    /// le reste lui est refusé ; en mode -p, sans outil de permission, rien
    /// n'est demandé à l'humain). `stem` nomme son fichier de configuration MCP.
    #[allow(clippy::too_many_arguments)]
    async fn run_reader(
        self: &Arc<Self>,
        provider: Provider,
        kind: AgentKind,
        task: Option<TaskId>,
        effort: Effort,
        at: &Path,
        token: &str,
        stem: &str,
        prompt: String,
        log: &Path,
        stop: oneshot::Receiver<()>,
    ) -> Outcome {
        match provider {
            Provider::Codex => {
                let mut cmd = Command::new(&self.config.codex);
                cmd.args(["exec", "--json", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C"])
                    .arg(at)
                    .arg("-c")
                    .arg(format!("mcp_servers.zyvro.url=\"{}\"", self.mcp.url()))
                    .arg("-c")
                    .arg("mcp_servers.zyvro.bearer_token_env_var=\"ZYVRO_TOKEN\"")
                    .arg("-c")
                    .arg("mcp_servers.zyvro.default_tools_approval_mode=\"approve\"")
                    .arg("-c")
                    .arg(format!("model_reasoning_effort=\"{}\"", effort.cli()))
                    .arg("-")
                    .env("ZYVRO_TOKEN", token)
                    .current_dir(at);
                if let Some(limit) = git::ceiling(at) {
                    cmd.env("GIT_CEILING_DIRECTORIES", limit);
                }
                run_agent(cmd, prompt, log, stop, |line| {
                    let Ok(event) = serde_json::from_str::<Value>(line) else { return LineEffect::None };
                    match event["type"].as_str() {
                        Some("turn.completed") => LineEffect::Turn(Tokens::from_codex(&event["usage"])),
                        Some("item.completed") if event["item"]["type"] == "agent_message" => {
                            LineEffect::Message(event["item"]["text"].as_str().unwrap_or("").to_owned())
                        }
                        _ => steps::codex_step(&event).map_or(LineEffect::None, LineEffect::Step),
                    }
                }, |effect| match effect {
                    LineEffect::Turn(t) => self.add_tokens(kind, task, t.billable()),
                    LineEffect::Step(step) => self.note_steps(kind, task, vec![step.clone()]),
                    LineEffect::Message(text) => self.note_steps(kind, task, steps::said(text).into_iter().collect()),
                    _ => {}
                }, || self.touch(kind, task))
                .await
            }
            Provider::Claude => {
                let root = self.engine.root().to_path_buf();
                let mcp_file = root.join(DATA_DIR).join("sessions").join(format!("{stem}.mcp.json"));
                let mcp_config = json!({
                    "mcpServers": { "zyvro": { "type": "http", "url": self.mcp.url(), "headers": { "Authorization": format!("Bearer {token}") } } }
                });
                let written = async {
                    tokio::fs::create_dir_all(mcp_file.parent().unwrap_or(&root)).await?;
                    tokio::fs::write(&mcp_file, mcp_config.to_string()).await
                }
                .await;
                if let Err(e) = written {
                    return Outcome { error: Some(format!("la configuration MCP n’a pas pu être écrite : {e}")), ..Outcome::default() };
                }
                let model = self.capped_model(if kind == AgentKind::Reviewer { &self.config.reviewer_model } else { &self.config.manager_model });
                let mut cmd = Command::new(&self.config.claude);
                cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--model"])
                    .arg(&model)
                    .args(["--effort", effort.cli()])
                    .arg("--strict-mcp-config")
                    .arg("--mcp-config")
                    .arg(&mcp_file)
                    .args(["-n", &format!("Atlas Editor · {stem}")])
                    .arg("--disallowedTools")
                    .args(READER_DENIED_TOOLS)
                    .arg("--allowedTools")
                    .args(reader_allowed_tools())
                    .current_dir(at);
                if let Some(limit) = git::ceiling(at) {
                    cmd.env("GIT_CEILING_DIRECTORIES", limit);
                }
                let mut meter = UsageMeter::default();
                let mut outcome = run_agent(cmd, prompt, log, stop, claude_effect, |effect| match effect {
                    LineEffect::Limits(limits) => self.observe_limits(limits),
                    LineEffect::Usage { message, tokens, steps } => {
                        self.note_steps(kind, task, steps.clone());
                        let t = meter.add(message, *tokens);
                        if t > 0 {
                            self.add_tokens(kind, task, t);
                        }
                    }
                    _ => {}
                }, || self.touch(kind, task))
                .await;
                // Le résultat final fait foi ; à défaut, ce que le flux a compté.
                if outcome.usage.is_none() && meter.total != Tokens::default() {
                    outcome.usage = Some(meter.total);
                }
                let _ = tokio::fs::remove_file(&mcp_file).await;
                outcome
            }
        }
    }

    // ------------------------------------------------------------ sessions

    async fn run_session(self: Arc<Self>, task: Task, stop: oneshot::Receiver<()>) {
        let started_at = now_ms();
        let name = session_name(task.id);
        let root = self.engine.root().to_path_buf();
        let finish = |this: &Arc<Self>| {
            this.book().sessions.remove(&task.id);
            this.engine.close_requests_of(&name);
            this.engine.poke();
        };

        let workdir = match self.workdir(task.id).await {
            Ok(dir) => dir,
            Err(e) => {
                self.fail_task(&task, &format!("L’emplacement de travail n’a pas pu être préparé : {e}"), None);
                finish(&self);
                return;
            }
        };

        let token = self.mcp.grant(Actor::Agent(name.clone()));
        let mcp_file = root.join(DATA_DIR).join("sessions").join(format!("{}.mcp.json", task.id));
        let mcp_config = json!({
            "mcpServers": { "zyvro": { "type": "http", "url": self.mcp.url(), "headers": { "Authorization": format!("Bearer {token}") } } }
        });
        let written = async {
            tokio::fs::create_dir_all(mcp_file.parent().unwrap_or(&root)).await?;
            tokio::fs::write(&mcp_file, mcp_config.to_string()).await
        }
        .await;
        if let Err(e) = written {
            self.mcp.revoke(&token);
            self.fail_task(&task, &format!("La configuration MCP n’a pas pu être écrite : {e}"), None);
            finish(&self);
            return;
        }

        // Un retour (vérifications, relecture) après un redémarrage d'Atlas Editor reprend
        // la conversation de la session, retrouvée dans son journal.
        let resume = {
            let book = self.book();
            let known = book.conversations.get(&task.id).cloned();
            let fresh = book.fresh.contains(&task.id);
            drop(book);
            known.or_else(|| {
                let returned = self.engine.read(|s| pending_feedback(s, task.id).is_some());
                (returned && !fresh).then(|| last_conversation(&root, task.id)).flatten()
            })
        };
        let checks = self.engine.read(|s| s.checks.clone()).unwrap_or_default();
        let map = self.engine.read(|s| s.project_map.clone());
        let policy = self.engine.read(|s| s.policy.clone());
        let knowledge = self.engine.read(|s| knowledge_section(s, &format!("{} {}", task.title, task.brief), KNOWLEDGE_GIVEN));
        // Le modèle et l'effort que le manager a choisis pour la tâche, un cran
        // d'effort de plus par retour, sous le plafond des réglages.
        let choice = self.engine.read(|s| models::for_session(s, s.tasks.get(&task.id).unwrap_or(&task)));
        let effort = choice.effort;
        let model = self.config.session_model.clone().unwrap_or_else(|| choice.model.cli().to_owned());
        let mut cmd = Command::new(&self.config.claude);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--model"])
            .arg(&model)
            .args(["--effort", effort.cli()])
            .arg("--strict-mcp-config")
            .arg("--mcp-config")
            .arg(&mcp_file)
            .args(["--permission-mode", "acceptEdits"])
            .args(["--permission-prompt-tool", "mcp__zyvro__zyvro_permission_request"])
            .args(["-n", &format!("Atlas Editor · {}", task.id)])
            .arg("--append-system-prompt")
            .arg(session_rules(&task, &checks, map.as_ref(), &knowledge))
            .arg("--allowedTools")
            .args(allowed_tools(&checks, &policy))
            // Une demande de permission attend l'humain : pas d'abandon après une minute.
            .env("MCP_TOOL_TIMEOUT", "86400000")
            .current_dir(&workdir);
        // Ses commandes Git restent dans son emplacement, quoi qu'il arrive au dossier.
        if let Some(limit) = git::ceiling(&workdir) {
            cmd.env("GIT_CEILING_DIRECTORIES", limit);
        }
        // Sans identité Git configurée, ses commits échoueraient.
        if let Some((name, email)) = git::commit_identity(&root) {
            for (key, value) in git::identity_env(&name, &email) {
                cmd.env(key, value);
            }
        }
        if let Some(conversation) = &resume {
            cmd.args(["--resume", conversation]);
        }

        let budget = task.budget;
        let already = self.engine.read(|s| s.tasks.get(&task.id).map_or(task.spent, |t| t.spent));
        let mut pending: u64 = 0;
        let mut flushed: u64 = 0;
        let mut meter = UsageMeter::default();
        let log = log_path(&root, &format!("session-{}", task.id));
        let feedback = self.engine.read(|s| pending_feedback(s, task.id));
        let serves = self.engine.read(|s| serves_line(s, &task));
        let prompt = match (&resume, feedback) {
            (Some(_), Some(Feedback { from, text })) => format!(
                "{from} sur ton travail : {text}\n\nCorrige dans ton worktree, vérifie, committe sur ta branche, puis repasse la tâche en review."
            ),
            (None, Some(Feedback { from, text })) => format!(
                "{}\n\nUne version précédente est déjà sur ta branche. {from} à prendre en compte : {text}",
                session_prompt(&task, serves.as_deref())
            ),
            (Some(_), None) if self.book().interrupted.remove(&task.id) => {
                "Atlas Editor a été fermé pendant ta session : reprends la tâche là où tu l’avais laissée (ton emplacement de travail est intact). Termine, vérifie, committe, puis rends compte.".to_owned()
            }
            (Some(_), None) => match self.book().resume_note.remove(&task.id) {
                Some(note) => note.to_owned(),
                None => "Reprends la tâche là où tu l’avais laissée : le budget a été relevé. Termine, vérifie, puis rends compte.".to_owned(),
            },
            (None, None) => session_prompt(&task, serves.as_deref()),
        };
        let lane = task.lane;
        let this = self.clone();
        let task_id = task.id;
        let outcome = run_agent(cmd, prompt, &log, stop, claude_effect, |effect| match effect {
            LineEffect::Init { conversation, .. } if !conversation.is_empty() => {
                let mut book = this.book();
                book.conversations.insert(task_id, conversation.clone());
                book.fresh.remove(&task_id);
            }
            LineEffect::Limits(limits) => this.observe_limits(limits),
            LineEffect::Usage { message, tokens, steps } => {
                this.note_steps(AgentKind::Session, Some(task_id), steps.clone());
                let t = meter.add(message, *tokens);
                if t == 0 {
                    return;
                }
                this.add_tokens(AgentKind::Session, Some(task_id), t);
                if lane == Lane::Subscription {
                    pending += t;
                    // Rendre compte par paquets : le journal reste léger.
                    if pending >= 25_000 {
                        this.system(tools::TASK_UPDATE, json!({ "task": task_id, "spent_add": pending }));
                        flushed += pending;
                        pending = 0;
                    }
                }
            }
            _ => {}
        }, || this.touch(AgentKind::Session, Some(task_id)))
        .await;

        // Le résultat final fait foi : le flux sous-compte les jetons de sortie
        // (il donne l'usage d'un message avant sa fin).
        let used = outcome.usage.unwrap_or(meter.total);
        if outcome.error.is_none() {
            self.record_run(Run {
                provider: Provider::Claude,
                role: RunRole::Session,
                agent: name.clone(),
                task: Some(task.id.to_string()),
                intent: Some(task.intent.to_string()),
                model: outcome.model.clone(),
                effort: Some(effort),
                started_at,
                ended_at: now_ms(),
                tokens: used,
                cost_cents: outcome.cost_usd.map(|usd| (usd * 100.0).round() as u64),
                turns: outcome.turns,
                outcome: outcome.run_outcome(),
            });
        }
        // Consommation restante : jetons pour l'abonnement, cents pour l'API.
        let rest = match lane {
            Lane::Subscription => used.billable().saturating_sub(flushed),
            Lane::Api => outcome.cost_usd.map_or(0, |usd| (usd * 100.0).ceil() as u64),
        };
        if rest > 0 {
            self.system(tools::TASK_UPDATE, json!({ "task": task.id, "spent_add": rest }));
        }
        self.mcp.revoke(&token);
        let _ = tokio::fs::remove_file(&mcp_file).await;
        // Son dernier message est son compte rendu complet (un audit, une analyse,
        // le détail de ce qu'elle a fait) : gardé avec la tâche, lisible dans la revue.
        if !outcome.stopped
            && let Some(report) = outcome.last_message.as_deref().map(str::trim).filter(|r| r.chars().count() >= REPORT_MIN_CHARS)
        {
            self.system(tools::TASK_UPDATE, json!({ "task": task.id, "report": report }));
        }

        let spent_now = already + flushed + rest;
        let current = self.engine.read(|s| s.tasks.get(&task.id).cloned());
        let Some(current) = current else {
            finish(&self);
            return;
        };

        if outcome.stopped {
            let held = self.book().held_tasks.contains(&task.id) || current.closed.is_some();
            if held {
                // Arrêtée par toi, le chien de garde ou une livraison : son état est déjà dit.
                self.system(tools::TASK_UPDATE, json!({ "task": task.id, "stage": "ready", "release_agent": true }));
            } else {
                // Arrêt demandé (fermeture d'Atlas Editor, tout arrêter) : la tâche sera reprise.
                self.system(tools::TASK_UPDATE, json!({ "task": task.id, "stage": "ready", "release_agent": true, "activity": "Session interrompue ; elle reprendra" }));
            }
        } else if lane == Lane::Subscription && spent_now > budget && current.stage < Stage::Review {
            self.book().held_tasks.insert(task.id);
            self.system(tools::TASK_UPDATE, json!({ "task": task.id, "flag": "interrupted", "release_agent": true, "activity": "Budget atteint" }));
            self.system(
                tools::ASK_HUMAN,
                json!({
                    "kind": "budget",
                    "title": format!("{} a atteint son budget : {}", task.id, current.budget_label()),
                    "task": task.id,
                    "body": truncate(outcome.last_message.as_deref().unwrap_or("La session a été arrêtée au budget."), 400),
                    "actions": [
                        { "id": action_id("more", task.id), "label": "+50 % et continuer", "key": "C", "variant": "primary" },
                        { "id": action_id("stop", task.id), "label": "Arrêter", "key": "X", "variant": "danger" }
                    ]
                }),
            );
        } else if outcome.failed && self.claude_exhausted() {
            // Pas un échec de la tâche : la limite de l'abonnement est atteinte.
            self.book().resume_note.insert(task.id, LIMIT_RESUME);
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task.id, "stage": "ready", "release_agent": true, "activity": "Limite Claude atteinte : reprise après sa réinitialisation" }),
            );
        } else if outcome.error.is_some() || outcome.failed {
            let why = outcome
                .error
                .or(outcome.last_message)
                .or_else(|| crate::clis::err_tail(&log, 6).map(|tail| format!("La session s’est arrêtée en erreur :\n{tail}")))
                .unwrap_or_else(|| "La session s’est arrêtée en erreur.".into());
            let why = match crate::clis::login_hint(Provider::Claude, &why) {
                Some(hint) => format!("{hint}\n\n{why}"),
                None => why,
            };
            self.fail_task(&current, &why, Some(&log));
        } else if let Some(why) = self.nothing_to_review(&current, &workdir).await {
            // Rien à relire ni à fusionner : l'humain voit pourquoi, au lieu d'une
            // revue vide qu'il approuverait pour rien.
            self.system(tools::TASK_UPDATE, json!({ "task": task.id, "stage": "ready" }));
            let why = match outcome.last_message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                Some(last) => format!("{why} Son dernier message : {}", truncate(last, 300)),
                None => why,
            };
            if current.flag == Some(Flag::Blocked) {
                self.fail_task(&current, &why, Some(&log));
            } else {
                // Souvent, c'est déjà fait (une autre tâche l'a fusionné) : se
                // clore en un clic, sans retenir la livraison de l'intention.
                self.nothing_changed(&current, &why, &log);
            }
        } else if current.stage < Stage::Review {
            // La session a fini sans rendre compte : on le fait pour elle.
            let summary = outcome.last_message.unwrap_or_default();
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task.id, "stage": "review", "activity": truncate(&format!("Session terminée. {summary}"), 240) }),
            );
        }
        finish(&self);
    }

    /// Une session d'implémentation qui finit bloquée, ou sans aucun commit ni
    /// modification sur sa branche, n'a rien à faire relire : pourquoi.
    /// Les explorations (audit, analyse) ne committent rien par nature.
    async fn nothing_to_review(&self, task: &Task, workdir: &Path) -> Option<String> {
        if task.role == Role::Explorer || task.stage > Stage::Review {
            return None;
        }
        if task.flag == Some(Flag::Blocked) {
            return Some(format!("La session s’est déclarée bloquée : {}", task.activity.as_deref().unwrap_or("sans dire pourquoi")));
        }
        let (root, dir, id) = (self.engine.root().to_path_buf(), workdir.to_path_buf(), task.id);
        let (commits, uncommitted) = tokio::task::spawn_blocking(move || (git::task_commits(&root, id), git::has_uncommitted_work(&dir)))
            .await
            .ok()?;
        (commits == Some(0) && !uncommitted).then(|| "La session a fini sans rien committer : sa branche n’a aucun changement.".to_owned())
    }

    fn claude_exhausted(&self) -> bool {
        let now = now_ms();
        self.engine.read(|s| s.costs.current(Provider::Claude, now).any(UsageLimit::exhausted))
    }

    /// Une session a fini sans rien changer : l'humain clôt la tâche (c'est
    /// déjà fait), la relance, ou la laisse.
    fn nothing_changed(&self, task: &Task, why: &str, log: &Path) {
        self.book().held_tasks.insert(task.id);
        self.system(tools::TASK_UPDATE, json!({ "task": task.id, "flag": "failed", "release_agent": true, "activity": "Rien changé : déjà fait ?" }));
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "fail",
                "title": format!("{} n’a rien changé : déjà fait ?", task.id),
                "task": task.id,
                "facts": [
                    { "label": "Pourquoi", "text": truncate(why, 600) },
                    { "label": "Journal", "text": log.display().to_string() }
                ],
                "actions": [
                    { "id": action_id("close", task.id), "label": "Clore : déjà fait", "key": "C", "variant": "primary" },
                    { "id": action_id("retry", task.id), "label": "Relancer", "key": "E", "variant": "secondary" },
                    { "id": action_id("stop", task.id), "label": "Laisser en l’état", "key": "X", "variant": "ghost" }
                ]
            }),
        );
    }

    fn fail_task(&self, task: &Task, why: &str, log: Option<&Path>) {
        self.book().held_tasks.insert(task.id);
        self.system(tools::TASK_UPDATE, json!({ "task": task.id, "flag": "failed", "release_agent": true, "activity": truncate(why, 200) }));
        let mut facts = vec![json!({ "label": "Pourquoi", "text": truncate(why, 400) })];
        if let Some(log) = log {
            facts.push(json!({ "label": "Journal", "text": log.display().to_string() }));
        }
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "fail",
                "title": format!("La session de {} s’est arrêtée en échec", task.id),
                "task": task.id,
                "facts": facts,
                "actions": [
                    { "id": action_id("retry", task.id), "label": "Relancer", "key": "E", "variant": "primary" },
                    { "id": action_id("stop", task.id), "label": "Laisser en l’état", "key": "X", "variant": "ghost" }
                ]
            }),
        );
    }
}

/// Ce que la session doit reprendre, d'après la dernière revue ou fusion de
/// la tâche : un retour de l'humain, ou un conflit à résoudre.
/// Un retour à transmettre à la session : qui le donne, et quoi.
#[derive(Debug, PartialEq)]
struct Feedback {
    from: &'static str,
    text: String,
}

/// La dernière décision humaine de revue ou de fusion d'une tâche.
fn last_human_review(state: &ProjectState, task: TaskId) -> Option<&Decision> {
    state
        .decisions
        .values()
        .filter(|d| d.task == Some(task) && matches!(d.kind, DecisionKind::Review | DecisionKind::Merge))
        .max_by_key(|d| d.id)
}

/// Quand l'humain a répondu pour la dernière fois sur cette tâche.
fn last_human_answer_at(state: &ProjectState, task: TaskId) -> u64 {
    state
        .decisions
        .values()
        .filter(|d| d.task == Some(task) && matches!(d.kind, DecisionKind::Review | DecisionKind::Merge))
        .filter_map(|d| d.resolution.as_ref().filter(|r| r.by == Actor::Human).map(|r| r.at))
        .max()
        .unwrap_or(0)
}

/// La dernière relecture croisée depuis la dernière réponse de l'humain.
fn latest_review(state: &ProjectState, task: TaskId) -> Option<&AgentReview> {
    let since = last_human_answer_at(state, task);
    state.reviews.get(&task)?.last().filter(|r| r.at > since || since == 0)
}

/// Tours de relecture croisée depuis la dernière réponse de l'humain.
fn review_rounds(state: &ProjectState, task: TaskId) -> usize {
    let since = last_human_answer_at(state, task);
    state.reviews.get(&task).map_or(0, |v| v.iter().filter(|r| r.at > since || since == 0).count())
}

const FROM_HUMAN: &str = "Retour de l’humain";
const FROM_REVIEWER: &str = "Retour du relecteur";
const FROM_ZYVRO: &str = "Retour d’Atlas Editor";

/// Ce que la session doit reprendre : le retour le plus récent, de l'humain
/// (ou un conflit à résoudre), du relecteur, ou des vérifications du projet.
fn pending_feedback(state: &ProjectState, task: TaskId) -> Option<Feedback> {
    let mut latest: Option<(u64, Option<Feedback>)> = None;
    let mut offer = |at: u64, feedback: Option<Feedback>| {
        if latest.as_ref().is_none_or(|(t, _)| at > *t) {
            latest = Some((at, feedback));
        }
    };
    // Une décision ouverte compte à sa création : le retour d'avant a été traité.
    if let Some(d) = last_human_review(state, task) {
        offer(d.resolution.as_ref().map_or(d.created_at, |r| r.at), decision_feedback(d));
    }
    if let Some(r) = state.reviews.get(&task).and_then(|v| v.last()) {
        offer(r.at, (r.verdict == Verdict::Changes).then(|| Feedback { from: FROM_REVIEWER, text: r.feedback() }));
    }
    if let Some(run) = state.check_runs.get(&task).and_then(|v| v.last()) {
        offer(run.at, (!run.passed()).then(|| Feedback { from: FROM_ZYVRO, text: run.feedback() }));
    }
    if let Some(main) = state.main_check.as_ref().filter(|m| m.task == task && m.reverted_by.is_some()) {
        offer(main.run.at, Some(Feedback { from: FROM_ZYVRO, text: main.feedback() }));
    }
    latest.and_then(|(_, feedback)| feedback)
}

fn decision_feedback(decision: &Decision) -> Option<Feedback> {
    let resolution = decision.resolution.as_ref()?;
    match resolution.answer.split_once('/').map(|(verb, _)| verb) {
        Some("changes") => Some(Feedback {
            from: FROM_HUMAN,
            text: resolution.note.clone().unwrap_or_else(|| "revois ton travail".to_owned()),
        }),
        Some("rework") => {
            let files = decision.facts.iter().find(|f| f.label == "Fichiers en conflit").map_or("", |f| f.text.as_str());
            Some(Feedback {
                from: FROM_ZYVRO,
                text: format!(
                    "ta branche entre en conflit avec la branche d’Atlas Editor ({files}). Intègre-la dans ta branche (git merge zyvro/integration), résous les conflits en gardant l’intention des deux côtés, vérifie, puis committe."
                ),
            })
        }
        _ => None,
    }
}

/// Échecs des vérifications depuis la dernière réponse de l'humain.
fn check_rounds(state: &ProjectState, task: TaskId) -> usize {
    let since = last_human_answer_at(state, task);
    state.check_runs.get(&task).map_or(0, |v| v.iter().filter(|r| !r.passed() && (r.at > since || since == 0)).count())
}

/// La cible des actions de la question sur les vérifications du projet.
const CHECKS_TARGET: &str = "checks";
/// Les décisions sur le dossier d'Atlas Editor lui-même (`untrack/zyvro`).
const DATA_TARGET: &str = "zyvro";

/// Les vérifications du projet passent avant toute relecture : `None` quand
/// elles sont faites et réussies sur le commit à relire (ou qu'il n'y en a pas).
fn checks_step(state: &ProjectState, task: &Task, head: Option<&str>) -> Option<ReviewStep> {
    let checks = state.checks.as_ref().filter(|c| !c.is_empty())?;
    let head = head?;
    let gates: Vec<GateState> = checks.commands().iter().map(|(g, _)| task.gates.get(*g)).collect();
    if gates.contains(&GateState::Running) {
        return Some(ReviewStep::Wait);
    }
    let current = state.check_runs.get(&task.id).and_then(|v| v.last()).filter(|r| r.commit == head);
    match current {
        Some(run) if run.passed() && gates.iter().all(|g| *g == GateState::Passed) => None,
        Some(run) if !run.passed() && gates.contains(&GateState::Failed) => Some(if check_rounds(state, task.id) >= MAX_CHECK_ROUNDS {
            ReviewStep::AskHuman
        } else {
            ReviewStep::SendBackChecks
        }),
        // Pas encore vérifié, ou vérifié sur un autre commit.
        _ => Some(ReviewStep::RunChecks),
    }
}

/// Relecteurs simultanés au plus (Codex est léger : une trentaine de Mo).
const MAX_REVIEWERS: usize = 2;
/// Diff montré au relecteur au plus ; au-delà, il lit les fichiers lui-même.
const MAX_DIFF_CHARS: usize = 60_000;

#[derive(Debug, PartialEq)]
enum ReviewStep {
    /// Une vérification ou une relecture est en cours.
    Wait,
    RunChecks,
    /// Les vérifications échouent : la session reprend avec leur sortie.
    SendBackChecks,
    StartReview,
    /// Le relecteur a trouvé de vrais problèmes : la session reprend.
    SendBack,
    /// À l'humain de relire (relecture faite, sautée, ou tours épuisés).
    AskHuman,
    /// Vérifiée et approuvée par le relecteur : Atlas Editor la fusionne (réglages).
    Merge,
}

/// L'étape suivante d'une tâche en revue, sans décision humaine ouverte.
fn review_step(state: &ProjectState, task: &Task, cross_review: bool, skipped: bool, head: Option<&str>, auto_merge: bool) -> ReviewStep {
    if let Some(step) = checks_step(state, task, head) {
        return step;
    }
    if !cross_review || skipped {
        return ReviewStep::AskHuman;
    }
    match task.gates.get(GateKind::Review) {
        GateState::Running => ReviewStep::Wait,
        GateState::Passed if auto_merge => ReviewStep::Merge,
        GateState::Passed => ReviewStep::AskHuman,
        GateState::Failed => match latest_review(state, task.id) {
            Some(r) if r.verdict == Verdict::Changes => {
                if review_rounds(state, task.id) >= MAX_REVIEW_ROUNDS {
                    ReviewStep::AskHuman
                } else {
                    ReviewStep::SendBack
                }
            }
            // Un « échec » sans relecture récente (ancien journal) : relire.
            _ => ReviewStep::StartReview,
        },
        GateState::Pending | GateState::Waiting => ReviewStep::StartReview,
    }
}

/// L'effort du relecteur : celui de la session qu'il relit (une tâche
/// difficile se relit avec autant de soin qu'elle s'écrit), au moins moyen.
fn reviewer_effort(state: &ProjectState, task: &Task) -> Effort {
    let current = state.tasks.get(&task.id).unwrap_or(task);
    models::for_session(state, current).effort.max(Effort::Medium).min(state.policy.max_effort)
}

fn reviewer_name(task: TaskId) -> String {
    format!("relecture-t-{}", task.0)
}

fn reviewer_prompt(task: &Task, diff: &str, previous: Option<&AgentReview>, checked: Option<&CheckRun>, knowledge: &str) -> String {
    let stats = DiffStats::of(&parse_unified(diff)).label();
    let checked = checked.map_or_else(String::new, |run| {
        let commands: Vec<&str> = run.results.iter().map(|r| r.command.as_str()).collect();
        format!(
            "\nVérifications lancées par Atlas Editor sur ce commit : {} ({}). Inutile de les relancer.\n",
            run.summary(),
            commands.join(", ")
        )
    });
    let shown: String = if diff.len() > MAX_DIFF_CHARS {
        let end = (0..=MAX_DIFF_CHARS).rev().find(|&i| diff.is_char_boundary(i)).unwrap_or(0);
        let cut = diff[..end].rfind('\n').unwrap_or(0);
        format!("{}\n[… diff tronqué : lis les fichiers concernés dans le worktree]", &diff[..cut])
    } else {
        diff.to_owned()
    };
    let previous = previous.map_or_else(String::new, |r| {
        format!(
            "\nRelecture précédente : la session devait corriger ceci.\n{}\nVérifie d’abord que c’est fait.\n",
            r.feedback()
        )
    });
    format!(
        "Tu es le relecteur d’Atlas Editor, un atelier où des agents IA écrivent le code et où un humain dirige. \
Une session Claude Code vient de terminer la tâche {id} sur la branche zyvro/{id}. Avant que l’humain la relise, tu la relis d’un œil neuf. \
Tu ne modifies rien : tu es en lecture seule, dans le worktree de la tâche.

Tâche {id} : {title}
Brief du manager :
{brief}

Compte rendu de la session : {activity}
{previous}{checked}
Changements de la branche depuis son point de départ sur zyvro/integration, la branche où Atlas Editor fusionne ({stats}). Pour comparer toi-même, utilise git diff zyvro/integration...HEAD, jamais main : la branche de l’humain peut avoir du retard et tu prendrais des fusions déjà faites pour des changements de la tâche.
```diff
{shown}
```

Vérifie, en restant économe (ne lis au-delà du diff que les fichiers nécessaires) :
- le brief est rempli, sans rien de plus ni de moins ;
- pas de bug, de régression, de fichier oublié ou hors sujet ;
- les vérifications annoncées (build, tests) sont plausibles ;
- les décisions de l’humain et les conventions ci-dessous sont respectées.
Ne demande des changements que pour de vrais problèmes, pas pour des préférences de style.

{knowledge}

Rends ton verdict en appelant une seule fois l’outil zyvro_review_submit du serveur MCP « zyvro » : task \"{id}\", verdict \"approve\" ou \"changes\", summary en une à trois phrases, findings (file, line, severity blocking/major/minor, text : ce qui ne va pas et quoi faire ; au moins un pour \"changes\"). Termine par une ligne de résumé.",
        id = task.id,
        title = task.title,
        brief = task.brief,
        activity = task.report().unwrap_or("aucun"),
    )
}

fn session_name(task: TaskId) -> String {
    format!("t-{}", task.0)
}

/// Outils autorisés d'office : ceux d'Atlas Editor, et Git en lecture et en commit
/// dans le worktree. Le reste passe par l'humain (Needs you).
const SESSION_ALLOWED_TOOLS: &[&str] = &[
    "mcp__zyvro",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git add:*)",
    "Bash(git commit:*)",
    "Bash(git merge:*)",
    "PowerShell(git status:*)",
    "PowerShell(git diff:*)",
    "PowerShell(git log:*)",
    "PowerShell(git add:*)",
    "PowerShell(git commit:*)",
    "PowerShell(git merge:*)",
];

/// Ce qu'un agent Claude en lecture seule (manager, relecteur) ne peut jamais
/// faire : il ne modifie aucun fichier.
const READER_DENIED_TOOLS: &[&str] = &["Edit", "MultiEdit", "Write", "NotebookEdit"];

/// Ce qu'un agent Claude en lecture seule lance sans demander : lire le dépôt et ses
/// commandes qui ne font que lire, Git en lecture, et les outils d'Atlas Editor.
fn reader_allowed_tools() -> Vec<String> {
    let mut tools: Vec<String> = ["mcp__zyvro", "Read", "Grep", "Glob"].iter().map(|t| (*t).to_owned()).collect();
    for prefix in READ_ONLY_COMMANDS.iter().chain(&["git status", "git diff", "git log"]) {
        for shell in ["Bash", "PowerShell"] {
            tools.push(format!("{shell}({prefix}:*)"));
        }
    }
    tools
}

/// En dessous, le dernier message n'est qu'un « c'est fait » : rien à garder.
const REPORT_MIN_CHARS: usize = 40;

/// Des commandes qui ne font que lire : une session les lance sans demander.
const READ_ONLY_COMMANDS: &[&str] = &[
    "cat", "ls", "head", "tail", "wc", "grep", "rg", "pwd", "git show", "git branch", "git rev-parse", "git ls-files",
    "Get-Content", "Get-ChildItem", "Select-String", "Select-Object", "Measure-Object",
];

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        s.chars().take(max).collect::<String>() + "…"
    }
}

/// Une tâche qu'une session peut prendre : prête, libre, sans exception, et
/// dont l'intention n'a pas été abandonnée.
/// Parmi les tâches retenues, celles qu'on a remises en route (prêtes, sans
/// drapeau, sans décision ouverte), avec de combien relever leur budget.
fn resumed_tasks(s: &ProjectState, held: &[TaskId]) -> Vec<(TaskId, u64)> {
    held.iter()
        .filter_map(|id| s.tasks.get(id))
        .filter(|t| t.stage == Stage::Ready && t.flag.is_none() && t.closed.is_none())
        .filter(|t| !s.open_decisions().any(|d| d.task == Some(t.id)))
        .map(|t| (t.id, if t.lane == Lane::Subscription && t.spent >= t.budget { t.spent - t.budget + t.budget / 2 } else { 0 }))
        .collect()
}

/// Les intentions abandonnées, et leurs décisions encore ouvertes (à clore).
fn dropped_leftovers(s: &ProjectState) -> (HashSet<IntentId>, Vec<DecisionId>) {
    let dropped: HashSet<IntentId> = s.intents.values().filter(|i| i.status == IntentStatus::Dropped).map(|i| i.id).collect();
    let decisions = s.open_decisions().filter(|d| s.intent_of(d).is_some_and(|i| dropped.contains(&i))).map(|d| d.id).collect();
    (dropped, decisions)
}

/// Les tours du manager coupés par une fermeture, à lui rendre (intention, où
/// reprendre le fil) ; pas ceux où une question ou un échec t'attend déjà.
fn cut_turns(s: &ProjectState) -> Vec<(IntentId, usize)> {
    s.intents
        .values()
        .filter(|i| i.turn_cut_short())
        .filter(|i| !s.open_decisions().any(|d| d.intent == Some(i.id) && matches!(d.kind, DecisionKind::Question | DecisionKind::Fail)))
        .map(|i| (i.id, i.after_last_reply()))
        .collect()
}

fn startable(s: &ProjectState, t: &Task) -> bool {
    t.stage == Stage::Ready
        && t.closed.is_none()
        && t.agent.is_none()
        && s.effective_flag(t).is_none()
        && s.intents.get(&t.intent).is_none_or(|i| i.status != IntentStatus::Dropped)
        && !budget::reached(s, t.intent)
}

#[derive(Clone, Debug, PartialEq)]
enum QuotaGate {
    /// Les agents de ce fournisseur peuvent partir.
    Open,
    /// Limite atteinte, ou seuil des réglages dépassé : on attend la réinitialisation.
    Hold,
}

/// Ce que le forfait d'un fournisseur permet, d'après les limites observées et
/// le seuil des réglages ; avec les anciennes questions d'usage à clore.
fn quota_gate(s: &ProjectState, provider: Provider, now: u64) -> (QuotaGate, Vec<(DecisionId, &'static str)>) {
    let stale = s
        .open_decisions()
        .filter(|d| d.kind == DecisionKind::Quota && d.requested_by == Actor::System)
        .map(|d| (d.id, "Remplacée par le seuil d’usage des Réglages."))
        .collect();
    let gate = match s.costs.tightest(provider, now) {
        Some(l) if l.exhausted() || l.percent >= s.policy.pause_at => QuotaGate::Hold,
        _ => QuotaGate::Open,
    };
    (gate, stale)
}

/// Décisions de cette tâche auxquelles Atlas Editor a déjà répondu seul par ce verbe.
fn auto_answers(s: &ProjectState, task: TaskId, verb: &str) -> usize {
    let prefix = format!("{verb}/");
    s.decisions
        .values()
        .filter(|d| d.task == Some(task))
        .filter_map(|d| d.resolution.as_ref())
        .filter(|r| r.by == Actor::System && r.answer.starts_with(&prefix))
        .count()
}

/// Le libellé « Tâches » d'une décision de plan : la version du plan qu'elle montre.
const PLAN_TASKS: &str = "Tâches";

fn plan_ids(tasks: &[&Task]) -> String {
    tasks.iter().map(|t| t.id.to_string()).collect::<Vec<_>>().join(", ")
}

/// Les demandes qu'Atlas Editor poserait sur cet état : plans à lancer et
/// livraisons à valider. Pour les démonstrations (exemple `ui_demo`) et les tests.
pub fn pending_asks(s: &ProjectState) -> Vec<Value> {
    let rates = Rates::of(&s.costs);
    let (mut asks, _) = plan_proposals(s, None, &rates);
    for (intent, st, reached) in budget_standings(s, &BTreeMap::new(), &rates) {
        if reached && let Some(i) = s.intents.get(&intent) {
            asks.push(budget_ask(s, i, &st, &rates));
        }
    }
    let (ready, _) = deliveries(s, None);
    asks.extend(ready.iter().filter_map(|id| s.intents.get(id)).map(|i| delivery_ask(s, i)));
    asks
}

/// Les décisions « Plan à lancer » à poser, et celles devenues sans objet.
/// Les plans de cette intention partent seuls : le réglage le veut, et
/// l'humain en a déjà lancé un (une de ses tâches a quitté l'état proposé).
fn chains(s: &ProjectState, intent: IntentId) -> bool {
    s.policy.chain_plans
        && s.intents.get(&intent).is_some_and(|i| i.tasks.iter().filter_map(|t| s.tasks.get(t)).any(|t| t.stage != Stage::Draft))
}

fn plan_proposals(s: &ProjectState, busy: Option<&str>, rates: &Rates) -> (Vec<Value>, Vec<(DecisionId, &'static str)>) {
    let open: Vec<&Decision> = s.open_decisions().filter(|d| d.kind == DecisionKind::Plan).collect();
    let shown = |d: &Decision| d.facts.iter().find(|f| f.label == PLAN_TASKS).map(|f| f.text.clone()).unwrap_or_default();
    let mut stale = Vec::new();
    for d in &open {
        let Some(intent) = d.intent.and_then(|i| s.intents.get(&i)) else {
            stale.push((d.id, "L’intention n’est plus là."));
            continue;
        };
        let current = plan_ids(&s.proposed_tasks(intent.id));
        if intent.status == IntentStatus::Dropped {
            stale.push((d.id, "L’intention est abandonnée."));
        } else if current.is_empty() {
            stale.push((d.id, "Plus de tâche proposée : le plan a été lancé ou retiré."));
        } else if current != shown(d) {
            stale.push((d.id, "Le plan a changé : sa nouvelle version t’est proposée."));
        }
    }
    let mut asks = Vec::new();
    for intent in s.intents.values().filter(|i| i.status != IntentStatus::Dropped) {
        let drafts = s.proposed_tasks(intent.id);
        // Le manager d'abord : il répond, et peut encore changer le plan.
        if drafts.is_empty() || intent.awaits_manager() || busy == Some(intent.id.to_string().as_str()) {
            continue;
        }
        let ids = plan_ids(&drafts);
        if open.iter().any(|d| d.intent == Some(intent.id) && shown(d) == ids) {
            continue;
        }
        let mut facts = vec![json!({ "label": PLAN_TASKS, "text": ids })];
        for t in &drafts {
            let deps = if t.depends_on.is_empty() {
                String::new()
            } else {
                format!(" · après {}", t.depends_on.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))
            };
            let touches = if t.touches.is_empty() { String::new() } else { format!(" · touche {}", t.touches.join(", ")) };
            facts.push(json!({ "label": t.id.to_string(), "text": format!("{} · {} · {}{deps}{touches}", t.title, t.role.display(), t.lane.format(t.budget)) }));
        }
        let budget: Vec<String> = [Lane::Subscription, Lane::Api]
            .into_iter()
            .filter_map(|lane| {
                let total: u64 = drafts.iter().filter(|t| t.lane == lane).map(|t| t.budget).sum();
                (total > 0).then(|| lane.format(total))
            })
            .collect();
        facts.push(json!({ "label": "Budget", "text": budget.join(" + ") }));
        facts.extend(estimate_facts(s, intent, &drafts, rates));
        let redone: Vec<String> = watchdog::redone(s, &drafts).into_iter().map(|(d, m)| format!("{d} refait {m}, déjà fusionnée")).collect();
        if !redone.is_empty() {
            facts.push(json!({ "label": "Déjà fait ?", "text": redone.join(" · ") }));
        }
        let n = drafts.len();
        asks.push(json!({
            "kind": "plan",
            "intent": intent.id,
            "title": format!("Plan à lancer : {n} tâche{}", if n > 1 { "s" } else { "" }),
            "body": intent.title(),
            "facts": facts,
            "actions": [
                { "id": action_id("launch", intent.id), "label": "Lancer le plan", "key": "L", "variant": "primary" },
                { "id": action_id("drop", intent.id), "label": "Abandonner l’intention", "key": "X", "variant": "danger" }
            ]
        }));
    }
    (asks, stale)
}

/// Les intentions à livrer (tout est fusionné, le manager n'a rien en cours
/// dessus, rien n'attend l'humain), et les livraisons devenues sans objet.
fn deliveries(s: &ProjectState, busy: Option<&str>) -> (Vec<IntentId>, Vec<(DecisionId, &'static str)>) {
    let stale = s
        .open_decisions()
        .filter(|d| d.kind == DecisionKind::Delivery)
        .filter(|d| d.intent.and_then(|i| s.intents.get(&i)).is_none_or(|i| i.status != IntentStatus::Delivered))
        .map(|d| {
            let dropped = d.intent.and_then(|i| s.intents.get(&i)).is_some_and(|i| i.status == IntentStatus::Dropped);
            (d.id, if dropped { "L’intention est abandonnée." } else { "L’intention reprend : de nouvelles tâches lui ont été ajoutées." })
        })
        .collect();
    let ready = s
        .intents
        .values()
        // Lancée et finie ; ou livrée sans décision ouverte (un retour échoué, puis laissé).
        .filter(|i| matches!(i.status, IntentStatus::Planned | IntentStatus::Delivered) && !i.tasks.is_empty())
        .filter(|i| i.tasks.iter().all(|t| s.tasks.get(t).is_none_or(Task::done)))
        .filter(|i| !i.awaits_manager() && busy != Some(i.id.to_string().as_str()))
        .filter(|i| !s.open_decisions().any(|d| d.intent == Some(i.id)))
        .map(|i| i.id)
        .collect();
    (ready, stale)
}

/// Le manager a posé plusieurs questions et l'humain n'a encore répondu qu'à
/// une partie, sans rien écrire d'autre : le manager attend les autres
/// réponses. Sur AGE, une réponse fermait les trois autres questions, que le
/// manager reposait ensuite une à une, un tour chacune.
fn awaits_other_answers(s: &ProjectState, intent: &Intent) -> bool {
    let asked = |d: &&Decision| d.requested_by == Actor::Manager && d.intent == Some(intent.id) && d.kind == DecisionKind::Question;
    if !s.open_decisions().any(|d| asked(&d)) {
        return false;
    }
    let answers: Vec<String> = s
        .decisions
        .values()
        .filter(asked)
        .filter(|d| d.resolution.as_ref().is_some_and(|r| r.by == Actor::Human))
        .map(|d| format!("{} → ", d.title))
        .collect();
    intent
        .messages
        .iter()
        .enumerate()
        .skip(intent.manager_read)
        .filter(|(i, m)| Intent::asks(*i, m))
        .all(|(_, m)| answers.iter().any(|a| m.text.starts_with(a.as_str())))
}

/// Quand une tâche de cette intention a été fusionnée pour la dernière fois.
fn last_merge_at(s: &ProjectState, intent: &Intent) -> Option<u64> {
    intent.tasks.iter().filter_map(|t| s.tasks.get(t)).filter(|t| t.stage == Stage::Merged).map(|t| t.updated_at).max()
}

/// Le travail fusionné de cette intention n'est pas encore parti vers le
/// dépôt distant : rien de poussé depuis sa dernière fusion.
fn needs_publication(s: &ProjectState, intent: &Intent) -> bool {
    let Some(merged) = last_merge_at(s, intent) else { return false };
    s.publications.get(&intent.id).is_none_or(|p| p.at < merged)
}

/// Le manager n'a rien dit depuis la dernière fusion de cette intention : il
/// en fait le bilan avant qu'elle soit présentée à l'humain.
fn needs_bilan(s: &ProjectState, intent: &Intent) -> bool {
    let last_merge = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).filter(|t| t.stage == Stage::Merged).map(|t| t.updated_at).max();
    let last_reply = intent.messages.iter().filter(|m| m.from == Actor::Manager).map(|m| m.at).max().unwrap_or(0);
    last_merge.is_some_and(|merged| last_reply < merged)
}

/// Les réponses du manager depuis la dernière fusion de cette intention.
fn replies_since_merge(s: &ProjectState, intent: &Intent) -> usize {
    let last_merge = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).filter(|t| t.stage == Stage::Merged).map(|t| t.updated_at).max().unwrap_or(0);
    intent.messages.iter().filter(|m| m.from == Actor::Manager && m.at >= last_merge).count()
}

/// Le jalon de cette intention, encore ouvert, dont des critères manquent.
fn unfinished_milestone<'a>(s: &'a ProjectState, intent: &Intent) -> Option<&'a Milestone> {
    intent.milestone.and_then(|id| s.milestone(id)).filter(|m| m.status == MilestoneStatus::Active && !m.criteria.is_empty() && !m.criteria_met())
}

/// Le manager a fait son bilan sans planifier ni demander, alors que des
/// critères du jalon manquent : Atlas Editor le relance une fois avant de livrer.
fn needs_push(s: &ProjectState, intent: &Intent) -> bool {
    unfinished_milestone(s, intent).is_some() && replies_since_merge(s, intent) == 1
}

fn push_note(s: &ProjectState, intent: &Intent) -> String {
    let Some(m) = unfinished_milestone(s, intent) else { return String::new() };
    let left: Vec<String> = m.criteria_left().iter().map(|(n, c)| format!("{n}. {}", c.text)).collect();
    format!(
        "Le jalon {id} n’est pas atteint : il manque encore {left}. Tu as fait le bilan sans planifier la suite. \
Planifie maintenant ce qui manque (zyvro_plan_commit), ou, si cela dépend vraiment de l’humain, pose-lui la question (zyvro_ask_human). \
Si un de ces critères est en fait atteint, coche-le (zyvro_roadmap_update, checks). Sans plan ni question, Atlas Editor lui présentera la livraison avec les critères manquants.",
        id = m.id,
        left = left.join(" ; ")
    )
}

/// Les comptes rendus donnés au manager pour son bilan, au plus.
const BILAN_REPORT_CHARS: usize = 6_000;
const BILAN_CHARS: usize = 14_000;

/// Ce qu'Atlas Editor demande au manager quand tout est fusionné, avec les comptes
/// rendus complets des sessions (le plus récent d'abord quand il faut couper).
fn bilan_note(s: &ProjectState, intent: &Intent) -> String {
    let mut note = "Bilan : toutes les tâches lancées de cette intention sont fusionnées. Relis la demande de l’humain dans le fil et les comptes rendus ci-dessous, puis :
- s’il reste du travail qu’il a demandé (une exploration ou un audit n’est qu’une étape : sa feuille de route se réalise ensuite), propose la suite tout de suite avec zyvro_plan_commit, sans attendre qu’il te relance ; ne lui pose une question que si une décision lui revient vraiment ;
- si l’intention est accomplie, dis-le en quelques lignes : ce qui a été fait, et ce qui resterait hors de ce qu’il a demandé. Atlas Editor lui présentera la livraison.".to_owned();
    if let Some(m) = intent.milestone.and_then(|id| s.milestone(id)).filter(|m| m.status == MilestoneStatus::Active && !m.criteria.is_empty()) {
        note.push_str(&format!(
            "\n- cette intention est le jalon {id} « {title} » : son contrat est plus bas, dans la feuille de route. Constate chacun de ses critères de sortie, atteint ou non, avec ce qui le montre \
(zyvro_roadmap_update, milestone \"{id}\", intent \"{intent}\", checks : [{{criterion, met, evidence}}]), d’après les comptes rendus et, au besoin, une lecture rapide du dépôt. \
Si un critère n’est pas atteint, planifie tout de suite ce qui manque (zyvro_plan_commit) : Atlas Editor ne livre pas un jalon incomplet. \
Ne t’arrête sans plan que si ce qui manque revient à l’humain (une décision, ou une action de sa part comme une URL ou un accès) : pose-lui alors la question (zyvro_ask_human).",
            id = m.id,
            title = m.title,
            intent = intent.id,
        ));
    }
    // Le dernier jalon ouvert vient d'être livré : la suite se propose dans le même tour.
    if let Some(m) = intent.milestone.filter(|m| rm::runs_dry(&s.roadmap, Some(*m))) {
        let later: Vec<String> = s.roadmap.iter().filter(|o| o.status == MilestoneStatus::Active && o.horizon == Horizon::Later).map(|o| format!("{} « {} »", o.id, o.title)).collect();
        note.push_str(&format!(
            "\n- {m} est le dernier jalon ouvert de « Maintenant » et « Ensuite » : propose aussi la suite de la feuille de route, 2 à 4 jalons (zyvro_roadmap_add), \
d’après ce qui vient d’être livré, le dépôt, sa carte et ce que l’humain a dit vouloir. Chacun est ce qu’une intention livrera en entier, avec objectif, périmètre, \
critères de sortie vérifiables et dépendances ; le prochain en « Maintenant ». Ne reprends pas ce qui est atteint{}. L’humain gardera ou écartera tes propositions : \
ne planifie aucune tâche pour elles.",
            if later.is_empty() { String::new() } else { format!(" ni ce qui attend en « Plus tard » ({})", later.join(", ")) }
        ));
    }
    if let Some(p) = s.publications.get(&intent.id) {
        note.push_str("\n\n");
        note.push_str(&p.for_manager());
    }
    let mut used = 0;
    let mut reports: Vec<String> = Vec::new();
    for task in intent.tasks.iter().rev().filter_map(|t| s.tasks.get(t)) {
        let Some(report) = task.report.as_deref().or(task.summary.as_deref()) else { continue };
        let room = BILAN_CHARS.saturating_sub(used).min(BILAN_REPORT_CHARS);
        if room < 200 {
            reports.push(format!("{} · {} : {}", task.id, task.title, truncate(task.summary.as_deref().unwrap_or(""), 200)));
            continue;
        }
        let text = truncate(report.trim(), room);
        used += text.chars().count();
        reports.push(format!("Compte rendu de {} · {} ({}) :
{text}", task.id, task.title, task.role.label()));
    }
    reports.reverse();
    if !reports.is_empty() {
        note.push_str("

");
        note.push_str(&reports.join("

"));
    }
    note
}

/// La décision « Livraison » : ce qui a changé, tâche par tâche, ce qui a été
/// appris et décidé, et ce que ça a coûté.
fn delivery_ask(s: &ProjectState, intent: &Intent) -> Value {
    let tasks: Vec<&Task> = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
    let mut facts: Vec<Value> = tasks
        .iter()
        .map(|t| json!({ "label": format!("{} · {}", t.id, t.title), "text": truncate(t.report().unwrap_or("Fusionnée."), 400) }))
        .collect();
    let archived = intent.tasks.len() - tasks.len();
    if archived > 0 {
        facts.push(json!({ "label": "Plus anciennes", "text": format!("{archived} tâche(s) fusionnée(s) depuis plus d’une semaine") }));
    }
    let tokens: u64 = tasks.iter().filter_map(|t| s.costs.tasks.get(&t.id)).map(|t| t.tokens.billable()).sum();
    if tokens > 0 {
        facts.push(json!({ "label": "Coût", "text": format!("{} jetons hors cache (sessions et relectures)", format_tokens(tokens)) }));
    }
    let learned: Vec<String> = s
        .knowledge
        .iter()
        .filter(|k| k.is_active() && k.task.is_some_and(|t| intent.tasks.contains(&t)))
        .map(|k| format!("{} {}", k.id, k.title))
        .collect();
    if !learned.is_empty() {
        facts.push(json!({ "label": "Savoir ajouté", "text": learned.join(" · ") }));
    }
    let decided: Vec<String> = s
        .decisions
        .values()
        .filter(|d| d.intent == Some(intent.id) && d.kind == DecisionKind::Question)
        .filter_map(|d| d.resolution.as_ref().filter(|r| r.by == Actor::Human).map(|r| format!("{} → {}", d.title, r.label)))
        .collect();
    if !decided.is_empty() {
        facts.push(json!({ "label": "Tes décisions", "text": decided.join(" · ") }));
    }
    if let Some(p) = s.publications.get(&intent.id) {
        let runs: Vec<&str> = p.ci.runs.iter().map(|r| r.url.as_str()).collect();
        let text = if runs.is_empty() { p.summary() } else { format!("{} · {}", p.summary(), runs.join(" · ")) };
        facts.push(json!({ "label": "Dépôt distant", "text": text }));
    }
    if let Some(text) = roadmap_fact(s, intent) {
        facts.push(json!({ "label": "Feuille de route", "text": text }));
    }
    let n = intent.tasks.len();
    let merged = format!("{n} tâche{s} fusionnée{s}.", s = if n > 1 { "s" } else { "" });
    let revert = json!({ "id": action_id("revert", intent.id), "label": "Revenir sur l’intention", "key": "R", "variant": "danger" });
    let (body, actions) = match unfinished_milestone(s, intent) {
        Some(m) => {
            let k = m.criteria_left().len();
            (
                format!(
                    "{merged} Mais {k} critère{s} du jalon {} manque{nt} : continue le jalon, ou valide quand même (il restera ouvert).",
                    m.id,
                    s = if k > 1 { "s" } else { "" },
                    nt = if k > 1 { "nt" } else { "" }
                ),
                json!([
                    { "id": action_id("continue", intent.id), "label": "Continuer le jalon", "key": "C", "variant": "primary" },
                    { "id": action_id("accept", intent.id), "label": "Valider quand même", "key": "V", "variant": "secondary" },
                    revert
                ]),
            )
        }
        None => (
            format!("{merged} Valide pour clore l’intention, ou écris au manager dans le fil pour une suite."),
            json!([{ "id": action_id("accept", intent.id), "label": "Valider", "key": "V", "variant": "primary" }, revert]),
        ),
    };
    json!({
        "kind": "delivery",
        "intent": intent.id,
        "title": format!("Livrée : {}", intent.title()),
        "body": body,
        "facts": facts,
        "actions": actions
    })
}

/// Ce que la livraison dit du jalon : son titre, puis chaque critère coché ou
/// non, avec ce qui le montre (une ligne chacun).
fn roadmap_fact(s: &ProjectState, intent: &Intent) -> Option<String> {
    let m = intent.milestone.and_then(|id| s.milestone(id))?;
    let mut lines = vec![match m.status {
        MilestoneStatus::Reached => format!("{} {} · atteint", m.id, m.title),
        _ if m.criteria_met() => format!("{} {} · tous les critères atteints", m.id, m.title),
        _ => format!("{} {}", m.id, m.title),
    }];
    for c in &m.criteria {
        let mark = if c.met { "✓" } else { "✗" };
        lines.push(match &c.evidence {
            Some(e) => format!("{mark} {} — {e}", c.text),
            None => format!("{mark} {}", c.text),
        });
    }
    Some(lines.join("\n"))
}

/// Les journaux d'agents gardés sur le disque : au-delà, ils partent au démarrage.
const LOGS_KEPT: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// Retire les journaux d'agents (`.zyvro/logs`) plus vieux que `max_age` ;
/// le journal du projet, lui, garde tout. Rend le nombre de fichiers retirés.
fn purge_old_logs(root: &Path, max_age: std::time::Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(root.join(DATA_DIR).join("logs")) else { return 0 };
    let now = std::time::SystemTime::now();
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.metadata().and_then(|m| m.modified()).ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age > max_age))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

fn log_path(root: &Path, name: &str) -> PathBuf {
    root.join(DATA_DIR).join("logs").join(format!("{name}-{}.jsonl", now_ms()))
}

/// La conversation Claude Code de la dernière session d'une tâche, d'après son
/// journal (`session-T-n-<ms>.jsonl`, dont les premiers événements portent `session_id`).
fn last_conversation(root: &Path, task: TaskId) -> Option<String> {
    use std::io::BufRead;
    let prefix = format!("session-{task}-");
    let latest = std::fs::read_dir(root.join(DATA_DIR).join("logs"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let at: u64 = name.strip_prefix(&prefix)?.strip_suffix(".jsonl")?.parse().ok()?;
            Some((at, e.path()))
        })
        .max_by_key(|(at, _)| *at)?;
    let file = std::io::BufReader::new(std::fs::File::open(latest.1).ok()?);
    file.lines().take(200).map_while(Result::ok).find_map(|line| {
        let event: Value = serde_json::from_str(&line).ok()?;
        event["session_id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned)
    })
}

/// Entrées du savoir jointes d'office à un agent, au plus.
const KNOWLEDGE_GIVEN: usize = 6;
/// Longueur d'une entrée jointe ; l'agent relit le reste s'il en a besoin.
const KNOWLEDGE_EXCERPT: usize = 320;

/// Le savoir qui semble s'appliquer à un travail, tel qu'un agent le reçoit à
/// son lancement : les entrées qui partagent au moins deux termes avec lui,
/// et les décisions de l'humain qui en partagent un.
fn knowledge_section(state: &ProjectState, about: &str, limit: usize) -> String {
    let found: Vec<String> = kn::search(&state.knowledge, about, 11, usize::MAX, false)
        .into_iter()
        .filter(|(k, score)| kn::Knowledge::matched(*score) >= 2 || k.kind == KnowledgeKind::Decision)
        .take(limit)
        .map(|(k, _)| format!("- {} · {} · {} : {}", k.id, k.kind.label(), k.title, truncate(&k.body.replace('\n', " "), KNOWLEDGE_EXCERPT)))
        .collect();
    if found.is_empty() {
        "Aucune entrée du savoir du projet ne semble s’appliquer.".to_owned()
    } else {
        format!("Savoir du projet qui semble s’appliquer (les décisions de l’humain s’imposent) :\n{}", found.join("\n"))
    }
}

/// La carte du projet telle qu'un agent la reçoit à son lancement.
fn map_section(map: Option<&ProjectMap>) -> String {
    match map {
        Some(m) => format!("Carte du projet (version {}, écrite par {}) :\n{}", m.version, m.by.label(), m.text),
        None => "Pas encore de carte du projet.".to_owned(),
    }
}

/// Messages du fil donnés au manager, au plus (les plus récents).
const THREAD_GIVEN: usize = 20;
/// Longueur d'un message du fil dans le prompt.
const MESSAGE_EXCERPT: usize = 2000;

/// Les tâches d'une intention, telles que le manager les voit.
fn tasks_section(state: &ProjectState, intent: &Intent) -> String {
    let rows: Vec<String> = intent
        .tasks
        .iter()
        .map(|id| match state.tasks.get(id) {
            Some(t) => {
                let report = t.report().map_or_else(String::new, |r| format!(" — {}", truncate(r, 200)));
                let touches = if t.touches.is_empty() { String::new() } else { format!(" [touche {}]", t.touches.join(", ")) };
                let choice = models::for_session(state, t).label();
                format!("- {} · {} · {} · {choice}{touches}{report}", t.id, t.stage.label(), t.title)
            }
            None => format!("- {id} · fusionnée depuis plus d’une semaine"),
        })
        .collect();
    if rows.is_empty() { "Aucune tâche pour l’instant.".to_owned() } else { rows.join("\n") }
}

/// Ajouté au manager quand le dossier n'est pas un dépôt Git.
const NO_GIT_NOTE: &str = "Important : ce dossier n’est pas un dépôt Git (aucun dossier .git). Aucune session ne peut démarrer tant qu’il ne l’est pas, même si le plan est lancé ; Atlas Editor l’affiche à l’humain avec un bouton « Initialiser Git ici ». Si l’humain dit que c’est un dépôt Git ou demande pourquoi rien ne démarre, ne le confirme pas : dis-lui qu’il n’y a pas de .git dans ce dossier, qu’il peut cliquer sur « Initialiser Git ici » ou ouvrir dans Atlas Editor le dossier où le dépôt est cloné. Ne repropose pas un plan pour autant : celui qui est lancé partira dès que Git sera là.";

/// Demandé au manager tant que l'intention n'a pas de nom : la liste et
/// l'en-tête du fil affichent ce titre.
fn naming_rule(id: IntentId) -> String {
    format!(
        "\n7. Cette intention n’a pas encore de titre : donne-lui-en un avec zyvro_intent_update (intent \"{id}\", title), en plus de ta réponse. \
3 à 6 mots, en français, à l’infinitif ou nominal, sans point final, comme « Système de fichiers virtuel production », « Corriger le menu Hollowfield » ou « Tests des règles de pluriel ». \
L’humain le voit dans la liste de ses intentions et en tête du fil."
    )
}

fn manager_prompt(intent: &Intent, tasks: &str, note: Option<&str>, map: Option<&ProjectMap>, knowledge: &str, choosing: &str, roadmap: &str) -> String {
    let skipped = intent.messages.len().saturating_sub(THREAD_GIVEN);
    let mut thread: Vec<String> = intent
        .messages
        .iter()
        .skip(skipped)
        .map(|m| {
            let who = match m.from {
                Actor::Human => "Humain",
                Actor::Manager => "Toi (manager)",
                _ => "Atlas Editor",
            };
            format!("[{who}] {}", truncate(m.text.trim(), MESSAGE_EXCERPT))
        })
        .collect();
    if skipped > 0 {
        thread.insert(0, format!("[… {skipped} messages plus anciens]"));
    }
    let mut prompt = format!(
        "Tu es le manager d’Atlas Editor, dans un atelier où des agents IA écrivent le code et où un humain dirige. \
Tu discutes avec l’humain dans le fil de son intention, et tu découpes le travail en tâches que des sessions Claude Code exécutent en parallèle, chacune dans son worktree Git. \
Tu ne codes pas et tu ne modifies aucun fichier. Pour lire le dépôt, sers-toi de tes commandes en lecture seule (lister, lire un fichier, chercher) ; pour agir (plan, questions, savoir, carte du projet), uniquement des outils MCP du serveur « zyvro ».

À chaque tour, en restant économe (chaque lecture coûte) :
1. Lis le fil plus bas et réponds au dernier message de l’humain. Une question, une remarque, une demande de changement : traite-la.
2. Pars de la carte du projet donnée plus bas : elle dit où vivent les choses. N’explore le dépôt que pour ce qu’elle ne couvre pas. Si elle manque, est fausse ou incomplète pour ce travail, réécris-la avec zyvro_project_map_update : courte et complète, utile au prochain agent.
3. Le savoir du projet qui semble s’appliquer est donné plus bas : respecte les décisions de l’humain, reprends les conventions dans les briefs. Cherche (zyvro_knowledge_search) seulement ce qui manque. \
La feuille de route du projet (ses jalons, au-delà de cette intention) est aussi plus bas. Si cette intention est un jalon, son contrat (objectif, périmètre, critères de sortie) est ton objectif : planifie pour atteindre tous ses critères, en plusieurs vagues s’il le faut. Sinon, si un jalon lui correspond clairement, rattache-la (zyvro_intent_update, intent \"{id}\", milestone). N’y propose un jalon (zyvro_roadmap_add) que si l’humain exprime un objectif durable qui n’y est pas : un jalon est ce qu’une intention livre en entier, avec ses critères de sortie, jamais une tâche ni un reste de tâche. Ne réécris pas ses jalons.
4. S’il faut du travail, propose le plan avec zyvro_plan_commit : des tâches petites et vérifiables (une session chacune), un brief précis (quoi, où, limites, comment vérifier), un rôle, des dépendances seulement quand elles sont réelles ; mais une tâche qui documente, teste ou utilise ce qu’une autre crée en dépend, même si elles touchent des fichiers différents (chaque session part de la branche principale telle qu’elle est à son lancement). \
Budget en jetons entiers : une session coûte déjà environ 50000 jetons au démarrage, compte donc 150000 à 400000 pour une petite tâche, jusqu’à 1000000 pour une grosse. \
Une tâche qui n’a plus d’objet (déjà faite par une autre, session finie sans rien changer, doublon) : clos-la avec zyvro_task_update (task, close : la raison en une phrase) ; elle ne retient plus la livraison de l’intention. Une tâche d’exploration (rôle explorer : audit, analyse) ne livre rien par elle-même : quand tout est fusionné, Atlas Editor te relance avec les comptes rendus complets pour que tu planifies la suite ; ne fais donc pas d’un audit tout le plan quand l’humain demande un résultat. Une intention livrée ou terminée se rouvre d’elle-même quand tu proposes une suite : ne demande pas à l’humain de la rouvrir. Pour chaque tâche, touches : les dossiers ou fichiers qu’elle modifiera, au plus juste (« crates/kage_i18n », « Cargo.lock » si elle ajoute une dépendance). Atlas Editor ne fait pas travailler en même temps deux tâches qui touchent les mêmes chemins, pour éviter les conflits de fusion : des tâches vraiment parallèles ont des touches disjointes. \
L’humain lance le premier plan d’une intention lui-même ; ensuite, sauf s’il a coupé ce réglage, Atlas Editor lance tes plans suivants de cette intention sans lui demander : ne lui dis donc pas de les lancer, dis ce que tu as lancé. Tant qu’un plan n’est pas lancé, un nouveau plan remplace toutes les tâches proposées : redonne alors toutes celles que tu veux garder. Sur une intention déjà lancée, ne propose que les tâches à ajouter ; pour changer une tâche lancée qu’aucune session n’a encore prise (« Prête » plus bas), redonne-la modifiée et nomme-la dans replaces, plutôt que d’en ajouter une deuxième qui ferait le même travail.
{choosing}
5. Si un choix revient vraiment à l’humain et bloque, pose-lui la question avec zyvro_ask_human (intent \"{id}\", au moins deux réponses, une recommandée ; chaque réponse se suffit à elle-même, avec des valeurs concrètes : jamais « indique les valeurs dans ta réponse », l’humain répond d’un clic). Pour un détail technique que tu peux trancher avec une valeur raisonnable, tranche et dis-le plutôt que de demander. Puis termine ton tour sans attendre : sa réponse arrivera dans le fil et tu seras relancé. Tes questions restées sans réponse sont closes quand l’humain écrit : s’il n’y a pas répondu dans le fil et qu’elles bloquent encore, repose-les. Une simple précision se demande dans ton message final.
6. N’appelle ni zyvro_task_update ni zyvro_intent_message. Ton dernier message est ta réponse dans le fil : court, en français, au tutoiement ; dis ce que tu proposes ou réponds, sans recopier le plan (l’humain le voit).{naming}

Intention {id}{name} ({status}).

Fil, du plus ancien au plus récent :
{thread}

Tâches de l’intention :
{tasks}",
        id = intent.id,
        name = intent.name.as_ref().map_or_else(String::new, |n| format!(" « {n} »")),
        naming = if intent.name.is_none() { naming_rule(intent.id) } else { String::new() },
        status = intent.status.label(),
        thread = thread.join("\n\n"),
    );
    if let Some(note) = note {
        prompt.push_str("\n\n");
        prompt.push_str(note);
    }
    if !roadmap.is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(roadmap);
    }
    prompt.push_str("\n\n");
    prompt.push_str(knowledge);
    prompt.push_str("\n\n");
    prompt.push_str(&map_section(map));
    prompt
}

/// Longueur de la feuille de route donnée au manager, au plus.
const ROADMAP_CHARS: usize = 3_000;

/// La feuille de route telle que le manager la reçoit : le jalon de cette
/// intention avec tout son contrat, puis les titres de Maintenant et
/// d'Ensuite (avec leurs dépendances), et les propositions qui attendent.
fn roadmap_section(s: &ProjectState, intent: &Intent) -> String {
    if s.roadmap.is_empty() {
        return "Pas encore de feuille de route pour ce projet.".to_owned();
    }
    let mut out = String::from("Feuille de route du projet :");
    let linked = intent.milestone.and_then(|id| s.milestone(id));
    if let Some(m) = linked {
        out.push_str(&format!("\nCette intention est le jalon {} « {} » ({}, {}).", m.id, m.title, m.horizon.label(), m.status.label()));
        if !m.goal.is_empty() {
            out.push_str(&format!("\nObjectif : {}", truncate(&m.goal.replace('\n', " "), 500)));
        }
        if !m.scope.is_empty() {
            out.push_str(&format!("\nPérimètre : {}", truncate(&m.scope.replace('\n', " "), 600)));
        }
        if !m.criteria.is_empty() {
            out.push_str("\nCritères de sortie (tous atteints, le jalon l’est) :");
            for (n, c) in m.criteria.iter().enumerate() {
                let state = if c.met { "atteint" } else { "à atteindre" };
                let why = c.evidence.as_deref().map_or_else(String::new, |e| format!(" — {e}"));
                out.push_str(&format!("\n{}. [{state}] {}{why}", n + 1, c.text));
            }
        }
        let others: Vec<String> = m.intents.iter().filter(|i| **i != intent.id).map(|i| intent_label(s, *i)).collect();
        if !others.is_empty() {
            out.push_str(&format!("\nAutres intentions pour ce jalon : {}", others.join(" ; ")));
        }
    }
    let label = |m: &Milestone| {
        let deps = rm::unmet_deps(&s.roadmap, m);
        if deps.is_empty() {
            format!("{} {}", m.id, m.title)
        } else {
            format!("{} {} (après {})", m.id, m.title, deps.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))
        }
    };
    for horizon in [Horizon::Now, Horizon::Next] {
        let rows: Vec<String> = rm::in_horizon(&s.roadmap, horizon)
            .filter(|m| m.status == MilestoneStatus::Active && Some(m.id) != linked.map(|l| l.id))
            .map(label)
            .collect();
        if !rows.is_empty() {
            out.push_str(&format!("\n{} : {}", horizon.label(), rows.join(" · ")));
        }
    }
    let later = rm::in_horizon(&s.roadmap, Horizon::Later).filter(|m| m.status == MilestoneStatus::Active).count();
    if later > 0 {
        out.push_str(&format!("\nPlus tard : {later} jalon{} (zyvro_roadmap pour le détail)", if later > 1 { "s" } else { "" }));
    }
    let proposed: Vec<String> = s.roadmap.iter().filter(|m| m.status == MilestoneStatus::Proposed).map(|m| format!("{} {}", m.id, m.title)).collect();
    if !proposed.is_empty() {
        out.push_str(&format!("\nTes propositions, en attente de l’humain : {}", proposed.join(" · ")));
    }
    truncate(&out, ROADMAP_CHARS)
}

fn intent_label(s: &ProjectState, id: IntentId) -> String {
    match s.intents.get(&id) {
        Some(i) => format!("{id} « {} » ({})", i.title(), i.status.label()),
        None => match s.chapters.get(&id) {
            Some(c) if !c.title.is_empty() => format!("{id} « {} » (archivée)", c.title),
            _ => format!("{id} (archivée)"),
        },
    }
}

/// La prochaine étape à ouvrir d'elle-même (réglage « Enchaîner la feuille de
/// route ») : rien n'est en cours, et c'est la première étape active de
/// « Maintenant » qu'aucune intention n'a jamais servie. Une étape commencée,
/// même abandonnée, n'est jamais rouverte seule : pas de boucle.
fn next_roadmap_start(s: &ProjectState) -> Option<&Milestone> {
    if !s.policy.chain_roadmap {
        return None;
    }
    let busy = s.intents.values().any(|i| matches!(i.status, IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned | IntentStatus::Delivered));
    if busy {
        return None;
    }
    rm::next_unstarted(&s.roadmap)
}


/// Outils accordés d'office aux sessions : Atlas Editor, Git, et les vérifications
/// du projet que l'humain a acceptées.
fn allowed_tools(checks: &Checks, policy: &Policy) -> Vec<String> {
    let mut tools: Vec<String> = SESSION_ALLOWED_TOOLS.iter().map(|t| (*t).to_owned()).collect();
    let prefixes = checks
        .commands()
        .into_iter()
        .map(|(_, command)| zyvro_core::checks::command_prefix(command).to_owned())
        .chain(checks.toolchain_commands().into_iter().map(str::to_owned))
        .chain(READ_ONLY_COMMANDS.iter().map(|c| (*c).to_owned()))
        .chain(policy.allowed_commands.iter().cloned());
    for prefix in prefixes {
        for shell in ["Bash", "PowerShell"] {
            let tool = format!("{shell}({prefix}:*)");
            if !tools.contains(&tool) {
                tools.push(tool);
            }
        }
    }
    tools
}

fn session_rules(task: &Task, checks: &Checks, map: Option<&ProjectMap>, knowledge: &str) -> String {
    let gates = if checks.is_empty() {
        "les barrières build et tests quand tu les lances (running) puis leur résultat (passed ou failed)".to_owned()
    } else {
        let list: Vec<String> = checks.commands().iter().map(|(g, c)| format!("{} : {c}", g.label())).collect();
        format!(
            "pas les barrières {} : Atlas Editor lance lui-même ces vérifications sur ta branche quand tu passes en review ({}), sur ce qui est commité. Lance-les avant, elles te sont accordées d’office{}",
            checks.commands().iter().map(|(g, _)| g.label()).collect::<Vec<_>>().join(", "),
            list.join(" ; "),
            if checks.commands().iter().any(|(_, c)| c.contains(zyvro_core::checks::PACKAGES)) {
                " ({packages} : -p suivi du nom de chaque crate que tu as touchée)"
            } else {
                ""
            }
        )
    };
    format!(
        "Tu es une session de travail d’Atlas Editor, sur la tâche {id}. Tu travailles dans un emplacement de travail Git, sur la branche zyvro/{id} : ne touche à rien en dehors de ce dossier. Les builds des tâches précédentes y sont gardés (target/, node_modules/…) : ne recompile pas tout, seul ce qui change sera reconstruit.
Rends compte avec l’outil zyvro_task_update (task: \"{id}\") : une ligne d’activité quand tu changes d’étape de travail ; {gates}.
Le savoir du projet qui semble s’appliquer à ta tâche est plus bas ; les décisions de l’humain s’imposent. Avant de redécouvrir autre chose, cherche (zyvro_knowledge_search). Enregistre ce qui servira aux suivants (zyvro_knowledge_record), court et vérifiable ; la structure du dépôt et les commandes vont dans la carte, pas dans le savoir. Si une entrée est fausse ou incomplète, corrige-la (zyvro_knowledge_update) ou retire-la (zyvro_knowledge_retire) plutôt que d’en ajouter une autre.
Ne sollicite l’humain (zyvro_ask_human) que si une décision lui revient vraiment ; sinon décide et avance.
{touches}
La carte du projet, plus bas, dit où vivent les choses : pars d’elle plutôt que de réexplorer. Si ton travail la rend fausse ou incomplète (module ajouté ou déplacé, fichier clé, commande, convention), réécris-la avec zyvro_project_map_update avant de passer en review.
Quand le travail est fait et vérifié : committe sur ta branche avec un message clair (une seule commande, accordée d’office : git commit -m \"titre\" -m \"détail\", ou -F avec un fichier écrit dans ton dossier ; pas de script qui l’enrobe, il te serait refusé ou demandé à l’humain), puis passe la tâche en review avec zyvro_task_update et une activité qui résume le résultat. Si tu ne peux pas aboutir, signale flag failed avec une activité qui dit pourquoi.

{knowledge}

{map}",
        id = task.id,
        map = map_section(map),
        touches = if task.touches.is_empty() {
            String::new()
        } else {
            let unmapped = map.filter(|m| m.has_room()).map(|m| m.unmapped(&task.touches)).unwrap_or_default();
            format!(
                "D’après le plan, ta tâche modifie : {}. D’autres tâches travaillent en parallèle sur le reste du dépôt : restes-y autant que possible, et si tu dois modifier ailleurs, dis-le dans ton compte rendu.{}",
                task.touches.join(", "),
                if unmapped.is_empty() {
                    String::new()
                } else {
                    format!(" La carte ne dit encore rien de {} : avant ta review, ajoute-y l’essentiel de ce que tu en as appris (Atlas Editor refuse la review sinon).", unmapped.join(", "))
                }
            )
        },
    )
}

fn session_prompt(task: &Task, serves: Option<&str>) -> String {
    let serves = serves.map_or_else(String::new, |line| format!("\n{line}"));
    format!("Tâche {} : {}\nRôle : {}{serves}\n\n{}", task.id, task.title, task.role.label(), task.brief)
}

/// L'étape de la feuille de route que sert la tâche, en une ligne : le sens du
/// travail, presque sans frais.
fn serves_line(s: &ProjectState, task: &Task) -> Option<String> {
    let m = s.intents.get(&task.intent).and_then(|i| i.milestone).and_then(|id| s.milestone(id))?;
    let goal = if m.goal.is_empty() { String::new() } else { format!(" : {}", truncate(&m.goal.replace('\n', " "), 240)) };
    Some(format!("Elle sert le jalon {} de la feuille de route du projet, « {} »{goal}", m.id, m.title))
}

// ------------------------------------------------------------ processus

/// Compte les jetons d'une session sans doublons : Claude Code répète l'usage
/// d'un message de l'API dans chacun de ses événements « assistant ».
#[derive(Default)]
struct UsageMeter {
    counted: std::collections::HashMap<String, Tokens>,
    total: Tokens,
}

impl UsageMeter {
    /// Ajoute l'usage d'un message ; renvoie les jetons hors cache nouveaux
    /// (0 s'il a déjà été compté).
    fn add(&mut self, message: &str, tokens: Tokens) -> u64 {
        let before = if message.is_empty() {
            Tokens::default()
        } else {
            self.counted.insert(message.to_owned(), tokens).unwrap_or_default()
        };
        let delta = before.growth_to(&tokens);
        self.total.add(&delta);
        delta.billable()
    }
}

enum LineEffect {
    None,
    /// Usage d'un tour complet (Codex).
    Turn(Tokens),
    /// Usage d'un message de l'API, identifié pour éviter les doublons (Claude Code).
    Usage { message: String, tokens: Tokens, steps: Vec<String> },
    /// Ce que fait un agent Codex (commande, outil).
    Step(String),
    Message(String),
    Init { conversation: String, model: Option<String> },
    Limits(Vec<UsageLimit>),
    Result { error: bool, cost_usd: Option<f64>, text: String, usage: Option<Tokens>, turns: Option<u32> },
}

#[derive(Default)]
struct Outcome {
    /// Arrêt demandé par Atlas Editor.
    stopped: bool,
    /// Code de sortie en erreur ou résultat en erreur.
    failed: bool,
    /// Le processus n'a pas pu démarrer.
    error: Option<String>,
    last_message: Option<String>,
    /// Coût au prix de l'API, tel que la CLI le donne.
    cost_usd: Option<f64>,
    /// Jetons du lancement : le résultat final, ou la somme des tours.
    usage: Option<Tokens>,
    model: Option<String>,
    turns: Option<u32>,
}

impl Outcome {
    fn run_outcome(&self) -> RunOutcome {
        if self.stopped {
            RunOutcome::Stopped
        } else if self.failed || self.error.is_some() {
            RunOutcome::Failed
        } else {
            RunOutcome::Done
        }
    }
}

/// Ce que dit une ligne du flux de Claude Code (`--output-format stream-json`).
fn claude_effect(line: &str) -> LineEffect {
    let Ok(event) = serde_json::from_str::<Value>(line) else { return LineEffect::None };
    match event["type"].as_str() {
        Some("system") if event["subtype"] == "init" => LineEffect::Init {
            conversation: event["session_id"].as_str().unwrap_or("").to_owned(),
            model: event["model"].as_str().map(str::to_owned),
        },
        Some("assistant") => {
            // Un même message de l'API peut arriver en plusieurs événements
            // (un par bloc de contenu) qui répètent son usage : on le
            // rattache à son identifiant pour ne le compter qu'une fois.
            let message = &event["message"];
            LineEffect::Usage {
                message: message["id"].as_str().unwrap_or("").to_owned(),
                tokens: Tokens::from_claude(&message["usage"]),
                steps: steps::claude_steps(message),
            }
        }
        Some("rate_limit_event") => LineEffect::Limits(UsageLimit::from_claude_event(&event, now_ms())),
        Some("result") => LineEffect::Result {
            error: event["is_error"].as_bool().unwrap_or(false),
            cost_usd: event["total_cost_usd"].as_f64(),
            text: event["result"].as_str().unwrap_or("").to_owned(),
            usage: event.get("usage").filter(|u| u.is_object()).map(Tokens::from_claude),
            turns: event["num_turns"].as_u64().map(|n| n as u32),
        },
        _ => LineEffect::None,
    }
}

/// Lance un agent : la consigne sur l'entrée standard, chaque ligne de sortie
/// copiée dans le journal sur disque puis interprétée.
async fn run_agent(
    mut cmd: Command,
    prompt: String,
    log: &Path,
    mut stop: oneshot::Receiver<()>,
    parse: impl Fn(&str) -> LineEffect,
    mut on_effect: impl FnMut(&LineEffect),
    alive: impl Fn(),
) -> Outcome {
    let mut outcome = Outcome::default();
    if let Some(dir) = log.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let stderr = std::fs::File::create(log.with_extension("err.log")).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(stderr).kill_on_drop(true);
    #[cfg(windows)]
    {
        // Pas de fenêtre de console pour les agents.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    crate::job::prepare(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let program = cmd.as_std().get_program().to_string_lossy().into_owned();
            outcome.error = Some(if e.kind() == std::io::ErrorKind::NotFound {
                format!("« {program} » est introuvable (ni installé, ni dans le PATH)")
            } else {
                format!("« {program} » ne se lance pas : {e}")
            });
            return outcome;
        }
    };
    crate::job::adopt(&child);
    let pid = child.id();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes()).await;
        // Fermer l'entrée : la consigne est complète.
        drop(stdin);
    }
    let mut journal = tokio::fs::File::create(log).await.ok();
    if let Some(stdout) = child.stdout.take() {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Ok(Some(line)) = line else { break };
                    alive();
                    if let Some(journal) = journal.as_mut() {
                        let _ = journal.write_all(line.as_bytes()).await;
                        let _ = journal.write_all(b"\n").await;
                    }
                    let effect = parse(&line);
                    match &effect {
                        LineEffect::Message(text) if !text.trim().is_empty() => outcome.last_message = Some(text.clone()),
                        LineEffect::Result { error, cost_usd, text, usage, turns } => {
                            outcome.failed |= *error;
                            outcome.cost_usd = *cost_usd;
                            outcome.turns = *turns;
                            if usage.is_some() {
                                outcome.usage = *usage;
                            }
                            if !text.trim().is_empty() {
                                outcome.last_message = Some(text.clone());
                            }
                        }
                        LineEffect::Turn(tokens) => outcome.usage.get_or_insert_default().add(tokens),
                        LineEffect::Init { model, .. } => outcome.model.clone_from(model),
                        _ => {}
                    }
                    on_effect(&effect);
                }
                _ = &mut stop => {
                    outcome.stopped = true;
                    crate::job::kill(&mut child).await;
                    break;
                }
            }
        }
    }
    match child.wait().await {
        Ok(status) if !status.success() && !outcome.stopped => outcome.failed = true,
        Err(e) => outcome.error = Some(e.to_string()),
        _ => {}
    }
    crate::job::forget(pid);
    outcome
}

/// Les tâches à lancer maintenant, parmi celles qui sont prêtes : celles qui
/// ont déjà leur emplacement d'abord (elles reprennent), puis autant de
/// nouvelles qu'il reste d'emplacements libres, sans dépasser `free`. Une
/// nouvelle tâche ne part pas si elle modifie les mêmes chemins qu'une tâche en
/// cours, ou qu'une autre choisie au même moment : leurs branches
/// entreraient en conflit. Une tâche déjà commencée reprend toujours (deux
/// tâches renvoyées en même temps ne s'attendent pas l'une l'autre).
fn pick_sessions(
    s: &ProjectState,
    mut ready: Vec<Task>,
    holding: &HashSet<TaskId>,
    has_own: &dyn Fn(TaskId) -> bool,
    slots: usize,
    free: usize,
) -> Vec<Task> {
    let mut open = slots.saturating_sub(holding.len());
    ready.sort_by_key(|t| (!holding.contains(&t.id), t.id));
    let mut picked: Vec<Task> = Vec::new();
    for task in ready {
        if picked.len() >= free {
            break;
        }
        let resuming = s.in_flight(&task);
        if !resuming && (s.overlap_blocker(&task).is_some() || picked.iter().any(|p| task.overlap_with(p).is_some())) {
            continue;
        }
        if !(holding.contains(&task.id) || has_own(task.id)) {
            if open == 0 {
                continue;
            }
            open -= 1;
        }
        picked.push(task);
    }
    picked
}

/// La branche d'Atlas Editor ne passe plus ses vérifications et l'humain n'a pas
/// encore répondu : une décision d'Atlas Editor propose de revenir sur la fusion
/// d'une tâche. (Revenir sur une intention, proposé par sa livraison, ne compte pas.)
fn main_is_broken(s: &ProjectState) -> bool {
    s.open_decisions().any(|d| {
        d.requested_by == Actor::System
            && d.actions.iter().any(|a| a.id.strip_prefix("revert/").is_some_and(|target| target.parse::<TaskId>().is_ok()))
    })
}

/// Ce que vaut un point de limite, d'après le projet qui l'a le mieux mesuré.
static SHARED_RATES: Mutex<BTreeMap<Provider, Rate>> = Mutex::new(BTreeMap::new());

/// Le réveil des budgets (et du chien de garde).
const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

const BUDGET_RESUME: &str = "Ta session a été arrêtée parce que l’intention avait dépassé son plafond ; l’humain l’a relevé. Reprends la tâche là où tu l’avais laissée, au plus court : termine, vérifie, committe, puis rends compte.";
const LIMIT_RESUME: &str = "Ta session s’est arrêtée sur la limite de l’abonnement Claude ; elle est réinitialisée. Reprends la tâche là où tu l’avais laissée : termine, vérifie, committe, puis rends compte.";

/// Où en est chaque intention plafonnée encore ouverte : sa situation, et si
/// son plafond est déjà atteint.
fn budget_standings(s: &ProjectState, live: &BTreeMap<IntentId, (u64, u64)>, rates: &Rates) -> Vec<(IntentId, Standing, bool)> {
    s.intents
        .values()
        .filter(|i| !i.status.is_closed())
        .filter_map(|i| {
            let st = budget::standing(s, i.id, live.get(&i.id).copied().unwrap_or_default(), rates)?;
            Some((i.id, st, budget::reached(s, i.id)))
        })
        .collect()
}

/// La décision « plafond atteint », avec le point fait par Atlas Editor (sans
/// appeler le manager : ce serait consommer encore).
fn budget_ask(s: &ProjectState, intent: &Intent, st: &Standing, rates: &Rates) -> Value {
    let tasks: Vec<&Task> = intent.tasks.iter().filter_map(|t| s.tasks.get(t)).collect();
    let merged: Vec<&&Task> = tasks.iter().filter(|t| t.stage == Stage::Merged).collect();
    let left: Vec<&&Task> = tasks.iter().filter(|t| t.stage != Stage::Merged && t.closed.is_none()).collect();
    let list = |ts: &[&&Task]| if ts.is_empty() { "aucune".to_owned() } else { ts.iter().map(|t| format!("{} {}", t.id, t.title)).collect::<Vec<_>>().join(" · ") };
    let raised = (u16::from(st.cap) * 3).div_ceil(2).min(u16::from(budget::MAX_CAP)) as u8;
    json!({
        "kind": "budget",
        "intent": intent.id,
        "title": format!("Plafond atteint : {}", budget::cap_label(st.cap)),
        "body": format!(
            "Atlas Editor ne lance plus de session pour elle ; celles en cours finissent leur tour. {} tâche{} fusionnée{}, {} restante{}.",
            merged.len(), if merged.len() > 1 { "s" } else { "" }, if merged.len() > 1 { "s" } else { "" },
            left.len(), if left.len() > 1 { "s" } else { "" }
        ),
        "facts": [
            { "label": "Consommé", "text": st.spent.label(rates) },
            { "label": "Fusionnées", "text": list(&merged) },
            { "label": "Restantes", "text": list(&left) }
        ],
        "actions": [
            { "id": action_id("more", intent.id), "label": format!("Relever à {raised} %"), "key": "C", "variant": "primary" },
            { "id": action_id("deliver", intent.id), "label": "Livrer ce qui est fait", "key": "L", "variant": "secondary" },
            { "id": action_id("drop", intent.id), "label": "Abandonner l’intention", "key": "X", "variant": "danger" }
        ]
    })
}

/// Ce que le plan va probablement consommer, et ce qu'il reste sous le plafond.
fn estimate_facts(s: &ProjectState, intent: &Intent, drafts: &[&Task], rates: &Rates) -> Vec<Value> {
    let estimate = budget::estimate(s, drafts, rates);
    let mut facts = vec![json!({ "label": "Estimation", "text": format!("environ {}", estimate.label(rates)) })];
    let cap = budget::cap(s, intent.id);
    if cap == 0 {
        facts.push(json!({ "label": "Plafond", "text": "aucun pour cette intention" }));
        return facts;
    }
    let spent = budget::Share::of(&budget::spent(s, intent.id), rates);
    let after = spent.claude + estimate.claude;
    facts.push(json!({ "label": "Plafond", "text": format!("{} (déjà consommé : {})", budget::cap_label(cap), format_percent(spent.claude)) }));
    if after > f64::from(cap) {
        facts.push(json!({
            "label": "Attention",
            "text": format!("ce plan dépasserait probablement le plafond ({} au total) : Atlas Editor s’arrêtera au plafond et te demandera", format_percent(after))
        }));
    }
    facts
}

/// Les dernières limites d'abonnement vues par l'un des projets ouverts dans
/// ce processus : Claude et Codex sont les mêmes comptes pour tous.
static SHARED_LIMITS: Mutex<Vec<UsageLimit>> = Mutex::new(Vec::new());

fn share_limits(limits: &[UsageLimit]) {
    let Ok(mut shared) = SHARED_LIMITS.lock() else { return };
    for l in limits {
        match shared.iter_mut().find(|k| k.provider == l.provider && k.window == l.window) {
            Some(known) if known.observed_at <= l.observed_at => *known = l.clone(),
            Some(_) => {}
            None => shared.push(l.clone()),
        }
    }
}

/// Cette observation apprend quelque chose : rien de connu, ou différente et pas plus ancienne.
fn teaches(known: Option<&UsageLimit>, seen: &UsageLimit) -> bool {
    known.is_none_or(|k| !k.same_as(seen) && k.observed_at <= seen.observed_at)
}

/// Toutes les combien la branche du projet essaie de suivre celle d'Atlas Editor.
const FOLLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Après un push : le temps laissé à GitHub pour lancer un workflow, la
/// cadence de lecture, l'attente au plus, et les erreurs de gh tolérées d'affilée.
const CI_APPEAR: std::time::Duration = std::time::Duration::from_secs(180);
const CI_POLL: std::time::Duration = std::time::Duration::from_secs(20);
const CI_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3 * 3600);
const CI_ERRORS: u32 = 5;

/// Ce que le manager sait de Git quand Atlas Editor pousse lui-même : sur AGE, il
/// demandait à l'humain l'adresse de chaque run de CI.
fn remote_note(up: &git::Upstream) -> String {
    format!(
        "Git et le dépôt distant sont l’affaire d’Atlas Editor : il fusionne les tâches vérifiées, fait suivre la branche de l’humain, la pousse vers {}/{} quand toutes les tâches de l’intention sont fusionnées, et suit la CI que ce push lance{}. \
Son résultat (adresses des runs, jobs en échec, fin du journal) t’est donné au bilan : c’est la preuve à citer pour un critère qui demande la CI. \
Ne demande jamais à l’humain de pousser, de lancer la CI ni de te donner l’adresse d’un run, et ne planifie pas de tâche pour ça ; si la CI échoue, planifie la correction.",
        up.remote,
        up.branch,
        if up.on_github() { " (GitHub Actions)" } else { "" }
    )
}

/// Les tâches encore en vie : pas fusionnées, d'une intention pas abandonnée.
/// Leur emplacement de travail leur reste.
fn alive_tasks(s: &ProjectState) -> HashSet<TaskId> {
    s.tasks
        .values()
        .filter(|t| !t.done() && s.intents.get(&t.intent).is_none_or(|i| i.status != IntentStatus::Dropped))
        .map(|t| t.id)
        .collect()
}

/// `.zyvro/` (journal, worktrees, journaux d'agents) n'a rien à faire dans
/// l'état Git du projet : on l'exclut localement, sans toucher au `.gitignore`.
async fn exclude_data_dir(root: &Path) {
    let exclude = root.join(".git").join("info").join("exclude");
    let current = tokio::fs::read_to_string(&exclude).await.unwrap_or_default();
    if current.lines().any(|l| l.trim() == "/.zyvro/" || l.trim() == ".zyvro/") {
        return;
    }
    if let Some(dir) = exclude.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let mut content = current;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str("/.zyvro/\n");
    let _ = tokio::fs::write(&exclude, content).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use zyvro_core::ids::MilestoneId;

    /// AGE, I-3 : quatre questions d'un coup (D-12 à D-15). Répondre à la
    /// première ne relance pas le manager, qui fermerait les trois autres pour
    /// les reposer une à une ; il reprend quand tout est répondu, ou dès que
    /// l'humain écrit autre chose.
    #[test]
    fn the_manager_waits_for_every_answer_to_his_questions() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Occupe-toi du jalon 1" }));
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        let ask = |title: &str| json!({ "kind": "question", "intent": "I-1", "title": title, "choices": [{ "key": "a", "label": "A", "recommended": true }, { "key": "b", "label": "B" }] });
        for title in ["Liaison des bibliothèques", "Modules chargés dynamiquement", "Exceptions et RTTI"] {
            j.call(&mut s, Actor::Manager, tools::ASK_HUMAN, ask(title));
        }
        let i1 = |s: &ProjectState| s.intents[&IntentId(1)].clone();
        assert!(!i1(&s).awaits_manager());
        j.call(&mut s, Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "a" }));
        assert!(i1(&s).awaits_manager() && awaits_other_answers(&s, &i1(&s)), "deux questions restent : le manager attend");
        j.call(&mut s, Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-2", "answer": "b" }));
        assert!(awaits_other_answers(&s, &i1(&s)));
        let mut wrote = s.clone();
        j.call(&mut wrote, Actor::Human, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "Fais au plus simple pour le reste." }));
        assert!(!awaits_other_answers(&wrote, &i1(&wrote)), "l'humain a écrit : le manager reprend");
        j.call(&mut s, Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-3", "answer": "a" }));
        assert!(!awaits_other_answers(&s, &i1(&s)), "tout est répondu : le manager reprend, avec les trois réponses");
    }

    #[test]
    fn repeated_message_usage_is_counted_once() {
        let mut meter = UsageMeter::default();
        let t = |input, output, cache_read| Tokens { input, output, cache_read, cache_write: 0 };
        // Trois événements pour un même message (texte, appel d'outil, appel d'outil).
        assert_eq!(meter.add("msg_a", t(46_189, 0, 9_000)), 46_189);
        assert_eq!(meter.add("msg_a", t(46_189, 0, 9_000)), 0);
        assert_eq!(meter.add("msg_a", t(46_189, 0, 9_000)), 0);
        // Un message dont l'usage grandit : seule la différence compte.
        assert_eq!(meter.add("msg_b", t(2_000, 0, 0)), 2_000);
        assert_eq!(meter.add("msg_b", t(2_000, 500, 0)), 500);
        // Sans identifiant, on compte tel quel.
        assert_eq!(meter.add("", t(10, 0, 0)), 10);
        assert_eq!(meter.total, Tokens { input: 48_199, output: 500, cache_read: 9_000, cache_write: 0 });
    }

    #[test]
    fn the_human_feedback_goes_back_to_the_session() {
        let dir = std::env::temp_dir().join(format!("zyvro-feedback-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Engine::open(&dir).unwrap();
        engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        engine
            .call(
                &Actor::Manager,
                tools::PLAN_COMMIT,
                json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }),
            )
            .unwrap();
        let review = |engine: &Engine| {
            engine
                .call(
                    &Actor::System,
                    tools::ASK_HUMAN,
                    json!({ "kind": "review", "title": "T-1 est prête", "task": "T-1", "actions": [
                        { "id": action_id("approve", TaskId(1)), "label": "Approuver" },
                        { "id": action_id("changes", TaskId(1)), "label": "Changer" }
                    ]}),
                )
                .unwrap()
        };
        review(&engine);
        engine.read(|s| assert_eq!(pending_feedback(s, TaskId(1)), None));
        engine
            .call(&Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "changes/T-1", "note": "garder l’API publique" }))
            .unwrap();
        engine.read(|s| {
            assert_eq!(pending_feedback(s, TaskId(1)), Some(Feedback { from: FROM_HUMAN, text: "garder l’API publique".into() }))
        });
        // Une nouvelle revue ouverte : le retour a été pris en compte.
        review(&engine);
        engine.read(|s| assert_eq!(pending_feedback(s, TaskId(1)), None));
        drop(engine);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn zyvro_pauses_at_the_threshold_of_the_settings() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let limit = |percent: u8, status: &str| UsageLimit {
            provider: Provider::Claude,
            window: "seven_day".into(),
            percent,
            resets_at: Some(50_000),
            status: status.into(),
            observed_at: 1_000,
        };
        let gate = |s: &ProjectState| quota_gate(s, Provider::Claude, 2_000).0;
        assert_eq!(gate(&s), QuotaGate::Open, "rien d’observé");
        j.record(&mut s, EventKind::UsageObserved { limit: limit(94, "allowed_warning") });
        assert_eq!(gate(&s), QuotaGate::Open);
        j.record(&mut s, EventKind::UsageObserved { limit: limit(95, "allowed_warning") });
        assert_eq!(gate(&s), QuotaGate::Hold, "le seuil par défaut est 95 %");
        assert_eq!(quota_gate(&s, Provider::Codex, 2_000).0, QuotaGate::Open, "Claude ne retient pas Codex");
        // L'humain monte le seuil : Atlas Editor continue jusqu'à la limite.
        j.call(&mut s, Actor::Human, tools::POLICY_SET, json!({ "pause_at": 100 }));
        assert_eq!(gate(&s), QuotaGate::Open);
        j.record(&mut s, EventKind::UsageObserved { limit: limit(100, "rejected") });
        assert_eq!(gate(&s), QuotaGate::Hold, "épuisée : plus rien ne part");
        // Une ancienne question d'usage est close par le réglage.
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, json!({ "kind": "quota", "title": "Limite", "actions": [{ "id": "go/x", "label": "Continuer" }, { "id": "wait/x", "label": "Attendre" }] }));
        assert_eq!(quota_gate(&s, Provider::Codex, 2_000).1.len(), 1);
    }

    #[test]
    fn an_intention_stops_at_its_cap_and_its_plan_shows_the_estimate() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Ajoute HELLO.md" }));
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        j.call(
            &mut s,
            Actor::Manager,
            tools::PLAN_COMMIT,
            json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "Écrire HELLO.md", "brief": "…", "role": "implementer", "budget": 1000000, "model": "opus" }] }),
        );
        let rates = Rates::of(&s.costs);
        let (asks, _) = plan_proposals(&s, None, &rates);
        let facts = asks[0]["facts"].as_array().unwrap();
        let fact = |label: &str| facts.iter().find(|f| f["label"] == label).map(|f| f["text"].as_str().unwrap().to_owned());
        assert!(fact("Estimation").unwrap().starts_with("environ 0,6 % de la semaine Claude"), "{facts:?}");
        assert_eq!(fact("Plafond").unwrap(), "10 % de la semaine (déjà consommé : 0 %)");
        assert!(fact("Attention").is_none());
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        let task = s.tasks[&TaskId(1)].clone();
        assert!(startable(&s, &task));
        // 5 M de Sonnet en cours : la moitié du plafond, rien ne se passe.
        let live = BTreeMap::from([(IntentId(1), (5_000_000, 0))]);
        let st = budget_standings(&s, &live, &rates);
        assert_eq!((st[0].1.used, st[0].2), (0.5, false));
        // Au plafond, constaté : plus aucune session pour elle, et la question à l'humain.
        j.record(&mut s, EventKind::IntentBudgetReached { intent: IntentId(1), percent: 10.0 });
        assert!(!startable(&s, &task));
        let ask = budget_ask(&s, &s.intents[&IntentId(1)], &st[0].1, &rates);
        let ids: Vec<&str> = ask["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["more/I-1", "deliver/I-1", "drop/I-1"]);
        assert_eq!(ask["actions"][0]["label"], "Relever à 15 %");
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, ask);
        // Relevé : elle repart.
        j.call(&mut s, Actor::Human, tools::INTENT_BUDGET, json!({ "intent": "I-1", "cap": 15 }));
        assert!(startable(&s, &task));
    }

    #[test]
    fn the_last_milestone_bilan_asks_the_manager_for_what_comes_next() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let add = |title: &str, horizon: &str| json!({ "title": title, "goal": "…", "criteria": ["ça marche"], "horizon": horizon });
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Plugins dynamiques", "now"));
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Éditeur visuel", "later"));
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Plugins", "milestone": "R-1" }));
        let note = bilan_note(&s, &s.intents[&IntentId(1)]);
        assert!(note.contains("R-1 est le dernier jalon ouvert"), "{note}");
        assert!(note.contains("ni ce qui attend en « Plus tard » (R-2 « Éditeur visuel »)"), "{note}");
        // Un autre jalon ouvert en « Maintenant » : rien à proposer.
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Rendu", "now"));
        assert!(!bilan_note(&s, &s.intents[&IntentId(1)]).contains("dernier jalon ouvert"));
    }

    #[test]
    fn tasks_that_touch_the_same_paths_do_not_run_together() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let task = |key: &str, touches: &[&str]| json!({ "key": key, "title": key, "brief": "…", "role": "implementer", "budget": 200000, "touches": touches });
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        let plan = json!({ "intent": "I-1", "tasks": [
            task("a", &["crates/kage_i18n"]),
            task("b", &["crates/kage_i18n/src/plural.rs"]),
            task("c", &["crates/kage_audio", "Cargo.lock"]),
            task("d", &["./Cargo.lock"]),
            task("e", &[])
        ] });
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, plan);
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        let ready = |s: &ProjectState| s.tasks.values().filter(|t| startable(s, t)).cloned().collect::<Vec<_>>();
        let none = HashSet::new();
        let ids = |tasks: Vec<Task>| tasks.into_iter().map(|t| t.id.0).collect::<Vec<_>>();
        // Au même moment : a, c et e ; b recouvre a, d recouvre c (Cargo.lock).
        assert_eq!(ids(pick_sessions(&s, ready(&s), &none, &|_| false, 9, 9)), vec![1, 3, 5]);
        // a tourne : b l'attend, même au tour suivant.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "running", "agent": "t-1" }));
        assert_eq!(s.overlap_blocker(&s.tasks[&TaskId(2)]), Some((TaskId(1), "crates/kage_i18n/src/plural.rs".to_owned())));
        assert_eq!(ids(pick_sessions(&s, ready(&s), &none, &|_| false, 9, 9)), vec![3, 5]);
        // Pas plus d'emplacements que prévu, ni de sessions.
        assert_eq!(ids(pick_sessions(&s, ready(&s), &none, &|_| false, 1, 9)), vec![3]);
        assert_eq!(ids(pick_sessions(&s, ready(&s), &none, &|_| false, 9, 1)), vec![3]);
        // a fusionnée : b peut partir.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "merged" }));
        assert!(ids(pick_sessions(&s, ready(&s), &none, &|_| false, 9, 9)).contains(&2));
    }

    #[test]
    fn a_proposed_plan_waits_for_the_human_then_the_intention_is_delivered() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let task = |key: &str| json!({ "key": key, "title": key, "brief": "…", "role": "implementer", "budget": 200000 });
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Ajoute les pluriels" }));
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a"), task("b")] }));
        // Pas pendant le tour du manager : il peut encore changer le plan.
        assert!(plan_proposals(&s, Some("I-1"), &Rates::of(&s.costs)).0.is_empty());
        let (asks, stale) = plan_proposals(&s, None, &Rates::of(&s.costs));
        assert_eq!((asks.len(), stale.len()), (1, 0));
        assert_eq!(asks[0]["facts"][0]["text"], json!("T-1, T-2"));
        assert_eq!(asks[0]["actions"][0]["id"], json!("launch/I-1"));
        assert!(!startable(&s, &s.tasks[&TaskId(1)]), "proposée, pas lancée");
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, asks[0].clone());
        assert!(plan_proposals(&s, None, &Rates::of(&s.costs)).0.is_empty(), "une seule décision par version du plan");

        // L'humain écrit : le manager répond d'abord, avec un plan revu.
        j.call(&mut s, Actor::Human, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "Une seule tâche suffit." }));
        assert!(plan_proposals(&s, None, &Rates::of(&s.costs)).0.is_empty());
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 3 });
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("ab")] }));
        let (asks, stale) = plan_proposals(&s, None, &Rates::of(&s.costs));
        assert_eq!(stale, vec![(DecisionId(1), "Le plan a changé : sa nouvelle version t’est proposée.")]);
        assert_eq!(asks[0]["facts"][0]["text"], json!("T-3"));
        j.call(&mut s, Actor::System, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": tools::EXPIRED }));

        // Le premier plan d'une intention attend toujours l'humain.
        assert!(!chains(&s, IntentId(1)), "rien n’est encore lancé : l’humain valide le premier plan");
        // Lancé, fait, fusionné : l'intention est livrée.
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        assert!(chains(&s, IntentId(1)), "lancée une fois, ses plans suivants partent seuls");
        let mut cut = s.clone();
        j.call(&mut cut, Actor::Human, tools::POLICY_SET, json!({ "chain_plans": false }));
        assert!(!chains(&cut, IntentId(1)), "le réglage coupé, chaque plan attend l’humain");
        assert!(startable(&s, &s.tasks[&TaskId(3)]));
        assert_eq!(deliveries(&s, None).0, Vec::<IntentId>::new());
        j.call(&mut s, Actor::Agent("t-3".into()), tools::TASK_UPDATE, json!({ "task": "T-3", "stage": "review", "activity": "Pluriels ajoutés, tests verts." }));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-3", "stage": "merged", "activity": "Fusionnée dans main (abc)" }));
        assert_eq!(deliveries(&s, Some("I-1")).0, Vec::<IntentId>::new(), "le manager travaille encore dessus");
        assert_eq!(deliveries(&s, None).0, vec![IntentId(1)]);
        // Fusionnée : elle part d'abord vers le dépôt distant, et le bilan attend la CI.
        assert!(needs_publication(&s, &s.intents[&IntentId(1)]));
        let merged_at = s.tasks[&TaskId(3)].updated_at;
        let run = zyvro_core::remote::CiRun {
            id: 7,
            name: "CI".into(),
            url: "https://github.com/o/r/actions/runs/7".into(),
            conclusion: "success".into(),
            jobs: 6,
            failed_jobs: vec![],
        };
        let publication = Publication {
            intent: IntentId(1),
            remote: "origin".into(),
            branch: "main".into(),
            commit: "abcdef0123".into(),
            error: None,
            ci: CiReport::of(vec![run], None),
            at: merged_at,
        };
        j.record(&mut s, EventKind::Published { publication });
        assert!(!needs_publication(&s, &s.intents[&IntentId(1)]), "poussée après sa dernière fusion");
        assert!(bilan_note(&s, &s.intents[&IntentId(1)]).contains("https://github.com/o/r/actions/runs/7"), "le manager a la preuve de la CI");
        // Avant la livraison, le bilan du manager, avec le compte rendu complet.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-3", "report": "## Audit
Trois lacunes, feuille de route en 2 incréments." }));
        assert!(needs_bilan(&s, &s.intents[&IntentId(1)]));
        assert!(bilan_note(&s, &s.intents[&IntentId(1)]).contains("feuille de route en 2 incréments"));
        j.call(&mut s, Actor::Manager, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "C’est fait : pluriels et tests." }));
        assert!(!needs_bilan(&s, &s.intents[&IntentId(1)]), "le manager a fait son bilan");
        let ask = delivery_ask(&s, &s.intents[&IntentId(1)]);
        assert_eq!(ask["facts"][0]["text"], json!("Pluriels ajoutés, tests verts."), "le compte rendu de la session, pas la fusion");
        assert_eq!(ask["actions"][0]["id"], json!("accept/I-1"));
        let remote = ask["facts"].as_array().unwrap().iter().find(|f| f["label"] == json!("Dépôt distant")).expect("la livraison dit ce qui est parti");
        assert_eq!(remote["text"], json!("Poussé sur origin/main (abcdef0) · CI réussie (CI : 6 jobs) · https://github.com/o/r/actions/runs/7"));
        assert!(!main_is_broken(&s), "une livraison qui propose de revenir sur l’intention ne bloque rien");

        // Une suite proposée rouvre l'intention : la livraison n'a plus d'objet.
        j.call(&mut s, Actor::System, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "delivered" }));
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, ask);
        assert!(!main_is_broken(&s), "la livraison ouverte ne bloque ni les fusions ni la branche du projet");
        let broken = json!({ "kind": "fail", "title": "cassée", "task": "T-3", "actions": [{ "id": "revert/T-3", "label": "Revenir" }, { "id": "keep/T-3", "label": "Garder" }] });
        let mut with_broken = s.clone();
        j.call(&mut with_broken, Actor::System, tools::ASK_HUMAN, broken);
        assert!(main_is_broken(&with_broken));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("suite")] }));
        assert_eq!(s.intents[&IntentId(1)].status, IntentStatus::Planned);
        assert_eq!(deliveries(&s, None).1.len(), 1);
        let (asks, _) = plan_proposals(&s, None, &Rates::of(&s.costs));
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0]["intent"].as_str().and_then(|i| i.parse::<IntentId>().ok()), Some(IntentId(1)), "la décision dit son intention : Atlas Editor y répond seul");

        // La suite était déjà faite (bot-bcso, T-12 et T-13) : la session finit
        // sans rien changer, et la tâche close ne retient plus la livraison.
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        let suite = *s.intents[&IntentId(1)].tasks.last().unwrap();
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": suite, "stage": "running", "agent": "t-4" }));
        let running = tools::execute(&s, &Actor::Manager, tools::TASK_UPDATE, json!({ "task": suite, "close": "déjà fait" }), 9_000);
        assert!(running.is_err(), "pas pendant que la session travaille");
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": suite, "stage": "ready", "flag": "failed", "release_agent": true }));
        assert_eq!(deliveries(&s, None).0, Vec::<IntentId>::new(), "une tâche en échec retient l’intention");
        let by_session = tools::execute(&s, &Actor::Agent("t-4".into()), tools::TASK_UPDATE, json!({ "task": suite, "close": "fini" }), 9_000);
        assert!(by_session.is_err(), "une session ne clôt pas sa tâche");
        j.call(&mut s, Actor::Manager, tools::TASK_UPDATE, json!({ "task": suite, "close": "Déjà fait par T-3" }));
        let closed = &s.tasks[&suite];
        assert_eq!((closed.closed.as_deref(), closed.flag, closed.done()), (Some("Déjà fait par T-3"), None, true));
        assert!(!startable(&s, closed), "une tâche close ne repart pas");
        assert!(!alive_tasks(&s).contains(&suite), "son emplacement de travail se libère");
        // La livraison d'avant la suite a expiré (Atlas Editor le fait à son passage).
        let (_, stale) = deliveries(&s, None);
        for (id, _) in stale {
            j.call(&mut s, Actor::System, tools::DECISION_RESOLVE, json!({ "decision": id, "answer": tools::EXPIRED }));
        }
        assert_eq!(deliveries(&s, None).0, vec![IntentId(1)]);
    }

    #[test]
    fn the_reviewer_sends_back_then_the_human_decides() {
        use zyvro_core::event::Event;
        let mut s = ProjectState::default();
        let (mut seq, mut at) = (0, 1_000);
        let mut call = |s: &mut ProjectState, actor: Actor, tool: &str, input: Value| {
            at += 10;
            for kind in tools::execute(s, &actor, tool, input, at).unwrap().events {
                seq += 1;
                s.apply(&Event { seq, at, actor: actor.clone(), tool: Some(tool.into()), kind });
            }
        };
        let reviewer = Actor::Agent(reviewer_name(TaskId(1)));
        let changes = json!({
            "task": "T-1", "verdict": "changes", "summary": "Une ligne en trop.",
            "findings": [{ "file": "NOTES.md", "line": 2, "severity": "blocking", "text": "Retirer la deuxième ligne." }]
        });
        let step = |s: &ProjectState| review_step(s, &s.tasks[&TaskId(1)], true, false, None, false);

        call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "agent": "t-1" }));
        assert_eq!(step(&s), ReviewStep::StartReview);
        assert_eq!(review_step(&s, &s.tasks[&TaskId(1)], false, false, None, true), ReviewStep::AskHuman, "relecture coupée : l’humain, même en fusion automatique");
        assert_eq!(review_step(&s, &s.tasks[&TaskId(1)], true, true, None, true), ReviewStep::AskHuman, "relecture impossible");

        // Premier tour : de vrais problèmes, la session reprend avec les remarques.
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "review", "state": "running" }] }));
        assert_eq!(step(&s), ReviewStep::Wait);
        call(&mut s, reviewer.clone(), tools::REVIEW_SUBMIT, changes.clone());
        assert_eq!(step(&s), ReviewStep::SendBack);
        let feedback = pending_feedback(&s, TaskId(1)).unwrap();
        assert_eq!(feedback.from, FROM_REVIEWER);
        assert!(feedback.text.contains("NOTES.md:2 (bloquant)"), "{}", feedback.text);

        // Second tour, encore des problèmes : l'humain tranche.
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "ready", "gates": [{ "gate": "review", "state": "pending" }] }));
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review" }));
        assert_eq!(step(&s), ReviewStep::StartReview);
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "review", "state": "running" }] }));
        call(&mut s, reviewer.clone(), tools::REVIEW_SUBMIT, changes);
        assert_eq!(review_rounds(&s, TaskId(1)), MAX_REVIEW_ROUNDS);
        assert_eq!(step(&s), ReviewStep::AskHuman);

        // L'humain demande autre chose : son retour passe, les tours repartent de zéro.
        call(&mut s, Actor::System, tools::ASK_HUMAN, json!({ "kind": "review", "title": "T-1", "task": "T-1", "actions": [
            { "id": action_id("approve", TaskId(1)), "label": "Approuver" },
            { "id": action_id("changes", TaskId(1)), "label": "Changer" }
        ]}));
        assert_eq!(pending_feedback(&s, TaskId(1)), None, "revue humaine ouverte");
        call(&mut s, Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "changes/T-1", "note": "garder la ligne 2" }));
        assert_eq!(pending_feedback(&s, TaskId(1)).map(|f| f.from), Some(FROM_HUMAN));
        assert_eq!(review_rounds(&s, TaskId(1)), 0);
        assert!(latest_review(&s, TaskId(1)).is_none());

        // La version suivante est relue et approuvée : à l'humain, sans retour en attente.
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "review", "state": "running" }] }));
        call(&mut s, reviewer, tools::REVIEW_SUBMIT, json!({ "task": "T-1", "verdict": "approve", "summary": "Corrigé." }));
        assert_eq!(step(&s), ReviewStep::AskHuman);
        assert_eq!(review_step(&s, &s.tasks[&TaskId(1)], true, false, None, true), ReviewStep::Merge, "fusion automatique");
        assert_eq!(pending_feedback(&s, TaskId(1)), None);
        assert_eq!(latest_review(&s, TaskId(1)).map(|r| r.verdict), Some(Verdict::Approve));
    }

    /// Un journal d'essai : outils et constats, dans l'ordre, horodatés.
    #[test]
    fn a_milestone_is_driven_to_its_exit_criteria() {
        let mut j = Journal { seq: 0, at: 1_000 };
        let mut s = ProjectState::default();
        let add = |title: &str, h: &str, deps: &[&str]| {
            json!({ "title": title, "goal": format!("{title} utilisable"), "scope": "Le cœur seulement", "criteria": ["mul exportée et testée", "div refuse zéro"], "horizon": h, "depends_on": deps })
        };
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Calcul de base", "now", &[]));
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Documentation du module", "now", &["R-1"]));
        j.call(&mut s, Actor::Human, tools::ROADMAP_ADD, add("Portage Linux", "later", &[]));
        j.call(&mut s, Actor::Manager, tools::ROADMAP_ADD, add("Profilage mémoire", "next", &[]));

        // Le pilote : coupé, rien ; activé, le premier jalon de Maintenant, avec tout son contrat.
        assert!(next_roadmap_start(&s).is_none());
        j.call(&mut s, Actor::Human, tools::POLICY_SET, json!({ "chain_roadmap": true }));
        assert_eq!(next_roadmap_start(&s).map(|m| m.id), Some(MilestoneId(1)));
        let text = rm::intent_text(next_roadmap_start(&s).unwrap());
        assert!(text.starts_with("Calcul de base\n\nJalon R-1 de la feuille de route, à livrer en entier."));
        assert!(text.contains("Périmètre : Le cœur seulement") && text.contains("\n2. div refuse zéro"));
        j.call(&mut s, Actor::System, tools::INTENT_SUBMIT, json!({ "text": text, "milestone": "R-1" }));
        let i1 = s.intents[&IntentId(1)].clone();
        assert!(i1.awaits_manager(), "ouverte par Atlas Editor, le manager la prend");
        assert!(next_roadmap_start(&s).is_none(), "une intention en cours");

        // Le manager reçoit le contrat du jalon ; R-2 attend R-1.
        let section = roadmap_section(&s, &i1);
        assert!(section.contains("Cette intention est le jalon R-1 « Calcul de base »"));
        assert!(section.contains("1. [à atteindre] mul exportée et testée"));
        assert!(section.contains("Maintenant : R-2 Documentation du module (après R-1)"));
        assert!(section.contains("en attente de l’humain : R-4 Profilage mémoire"));
        let prompt = manager_prompt(&i1, "", None, None, "", "", &section);
        assert!(prompt.contains("planifie pour atteindre tous ses critères") && prompt.contains("Cette intention est le jalon R-1"));

        // Une première vague, fusionnée : le bilan demande de constater les critères.
        let task = |k: &str| json!({ "key": k, "title": k, "brief": "…", "role": "implementer", "budget": 200000 });
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("mul")] }));
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        let serves = serves_line(&s, &s.tasks[&TaskId(1)]).unwrap();
        assert!(session_prompt(&s.tasks[&TaskId(1)], Some(&serves)).contains("Elle sert le jalon R-1 de la feuille de route du projet, « Calcul de base »"));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "merged" }));
        let i1 = s.intents[&IntentId(1)].clone();
        assert!(needs_bilan(&s, &i1));
        assert!(bilan_note(&s, &i1).contains("checks : [{criterion, met, evidence}]") && bilan_note(&s, &i1).contains("Atlas Editor ne livre pas un jalon incomplet"));

        // Bilan sans plan alors qu'un critère manque : une relance, une seule.
        let checks = json!({ "milestone": "R-1", "intent": "I-1", "checks": [{ "criterion": 1, "met": true, "evidence": "npm test : ok" }, { "criterion": 2, "met": false, "evidence": "div absente" }] });
        j.call(&mut s, Actor::Manager, tools::ROADMAP_UPDATE, checks);
        j.call(&mut s, Actor::Manager, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "mul est faite." }));
        let i1 = s.intents[&IntentId(1)].clone();
        assert!(!needs_bilan(&s, &i1) && needs_push(&s, &i1));
        assert!(push_note(&s, &i1).contains("il manque encore 2. div refuse zéro"));
        j.call(&mut s, Actor::Manager, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "Toujours pas de div." }));
        let i1 = s.intents[&IntentId(1)].clone();
        assert!(!needs_push(&s, &i1), "relancé une fois : Atlas Editor livre en montrant ce qui manque");
        let ask = delivery_ask(&s, &i1);
        assert_eq!(ask["actions"][0]["id"], json!("continue/I-1"));
        assert_eq!(ask["actions"][1]["label"], json!("Valider quand même"));
        let fact = ask["facts"].as_array().unwrap().iter().find(|f| f["label"] == "Feuille de route").cloned().unwrap();
        assert_eq!(fact["text"], json!("R-1 Calcul de base\n✓ mul exportée et testée — npm test : ok\n✗ div refuse zéro — div absente"));

        // Le manager finit le jalon : tout est coché, la livraison se valide simplement.
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("div")] }));
        j.call(&mut s, Actor::System, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-2", "stage": "merged" }));
        j.call(&mut s, Actor::Manager, tools::ROADMAP_UPDATE, json!({ "milestone": "R-1", "checks": [{ "criterion": 2, "met": true, "evidence": "div(1, 0) lève" }] }));
        j.call(&mut s, Actor::Manager, tools::INTENT_MESSAGE, json!({ "intent": "I-1", "text": "Jalon terminé." }));
        let i1 = s.intents[&IntentId(1)].clone();
        assert!(!needs_bilan(&s, &i1) && !needs_push(&s, &i1));
        let ask = delivery_ask(&s, &i1);
        assert_eq!((ask["actions"][0]["id"].clone(), ask["actions"][0]["label"].clone()), (json!("accept/I-1"), json!("Valider")));
        assert!(roadmap_fact(&s, &i1).unwrap().starts_with("R-1 Calcul de base · tous les critères atteints"));

        // Validée (Atlas Editor dit alors le jalon atteint) : R-2 se débloque et s'ouvre seul.
        j.call(&mut s, Actor::System, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "delivered" }));
        assert!(next_roadmap_start(&s).is_none(), "livrée, pas encore validée");
        j.call(&mut s, Actor::Human, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "done" }));
        assert!(next_roadmap_start(&s).is_none(), "R-2 attend que R-1 soit atteint");
        j.call(&mut s, Actor::System, tools::ROADMAP_UPDATE, json!({ "milestone": "R-1", "status": "reached", "reason": "Livré par I-1" }));
        assert_eq!(next_roadmap_start(&s).map(|m| m.id), Some(MilestoneId(2)));
        // Un jalon commencé puis abandonné n'est jamais rouvert seul.
        j.call(&mut s, Actor::System, tools::INTENT_SUBMIT, json!({ "text": "Documentation", "milestone": "R-2" }));
        j.call(&mut s, Actor::Human, tools::INTENT_UPDATE, json!({ "intent": "I-2", "status": "dropped" }));
        assert!(next_roadmap_start(&s).is_none());
    }

    struct Journal {
        seq: u64,
        at: u64,
    }

    impl Journal {
        fn call(&mut self, s: &mut ProjectState, actor: Actor, tool: &str, input: Value) {
            self.at += 10;
            for kind in tools::execute(s, &actor, tool, input, self.at).unwrap().events {
                self.seq += 1;
                s.apply(&zyvro_core::event::Event { seq: self.seq, at: self.at, actor: actor.clone(), tool: Some(tool.into()), kind });
            }
        }

        fn record(&mut self, s: &mut ProjectState, kind: EventKind) {
            self.at += 10;
            self.seq += 1;
            s.apply(&zyvro_core::event::Event { seq: self.seq, at: self.at, actor: Actor::System, tool: None, kind });
        }

        fn checked(&mut self, s: &mut ProjectState, commit: &str, passed: bool) {
            use zyvro_core::checks::{CheckResult, CheckStatus};
            let status = if passed { CheckStatus::Passed } else { CheckStatus::Failed };
            let run = CheckRun {
                commit: commit.into(),
                dirty: false,
                results: vec![CheckResult { gate: GateKind::Tests, command: "npm test".into(), status, duration_ms: 5, output: "1 échec".into() }],
                at: self.at + 10,
            };
            let state = run.gate_state(GateKind::Tests);
            self.record(s, EventKind::ChecksRan { task: TaskId(1), run });
            self.call(s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "tests", "state": state }] }));
        }
    }

    #[test]
    fn agents_receive_the_knowledge_that_applies() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let fact = |title: &str, body: &str| json!({ "kind": "convention", "title": title, "body": body });
        j.call(&mut s, Actor::Agent("t-1".into()), tools::KNOWLEDGE_RECORD, fact("Tests unitaires dans le module concerné", "Sous #[cfg(test)] mod tests, à côté du code."));
        j.call(&mut s, Actor::Agent("t-1".into()), tools::KNOWLEDGE_RECORD, fact("Messages de commit en français", "Une ligne au présent."));
        j.call(&mut s, Actor::Manager, tools::ASK_HUMAN, json!({ "kind": "question", "title": "Format des durées affichées", "choices": [{ "key": "1", "label": "« 5 h 20 »" }, { "key": "2", "label": "« 5:20 »" }] }));
        j.call(&mut s, Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "1" }));

        let given = knowledge_section(&s, "Ajouter un test unitaire pour format_duration avec 59 secondes", 6);
        assert!(given.contains("K-1 · Convention · Tests unitaires dans le module concerné"), "{given}");
        assert!(given.contains("K-3 · Décision · Format des durées affichées"), "{given}");
        assert!(!given.contains("K-2"), "sans rapport : {given}");
        assert_eq!(knowledge_section(&s, "Changer le logo", 6), "Aucune entrée du savoir du projet ne semble s’appliquer.");
    }

    #[test]
    fn a_reverted_merge_sends_the_recipe_to_the_session() {
        use zyvro_core::checks::{CheckResult, CheckStatus};
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        let failed = CheckResult { gate: GateKind::Merge, command: "cargo xtask gate --workspace".into(), status: CheckStatus::Failed, duration_ms: 1, output: "erreur E0308".into() };
        let mut check = MainCheck { task: TaskId(1), into: "main".into(), run: CheckRun { commit: "c7a1d30".into(), dirty: false, results: vec![failed], at: j.at + 10 }, reverted_by: None };
        j.record(&mut s, EventKind::MainChecked { check: check.clone() });
        assert_eq!(pending_feedback(&s, TaskId(1)), None, "tant que l'humain n'a pas choisi d'annuler");
        check.reverted_by = Some("a966eef".into());
        j.record(&mut s, EventKind::MainChecked { check });
        let feedback = pending_feedback(&s, TaskId(1)).unwrap();
        assert_eq!(feedback.from, FROM_ZYVRO);
        assert!(feedback.text.contains("git merge main") && feedback.text.contains("git revert --no-edit a966eef"), "{}", feedback.text);
        assert!(feedback.text.contains("erreur E0308"));
    }

    #[test]
    fn an_abandoned_intent_starts_no_session() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        assert!(startable(&s, &s.tasks[&TaskId(1)]));
        j.call(&mut s, Actor::Human, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "dropped" }));
        assert!(!startable(&s, &s.tasks[&TaskId(1)]));
    }

    #[test]
    fn an_abandoned_intent_closes_what_waits_for_it() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, json!({ "kind": "fail", "title": "T-1 en échec", "task": "T-1", "actions": [] }));
        assert_eq!(dropped_leftovers(&s).1, Vec::<DecisionId>::new(), "pas abandonnée : rien à clore");
        j.call(&mut s, Actor::Human, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "dropped" }));
        let (dropped, open) = dropped_leftovers(&s);
        assert!(dropped.contains(&IntentId(1)));
        assert_eq!(open.len(), 1, "l'échec de sa tâche n'attend plus personne");
    }

    #[test]
    fn old_agent_logs_are_purged_and_recent_ones_kept() {
        let root = std::env::temp_dir().join(format!("zyvro-purge-{}", std::process::id()));
        let logs = root.join(DATA_DIR).join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("session-T-1-1.jsonl"), "{}").unwrap();
        assert_eq!(purge_old_logs(&root, std::time::Duration::from_secs(3600)), 0, "récent : gardé");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(purge_old_logs(&root, std::time::Duration::from_millis(1)), 1, "plus vieux que la limite : retiré");
        assert_eq!(purge_old_logs(&root.join("absent"), LOGS_KEPT), 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_task_resumed_by_hand_is_released_with_room_to_finish() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 450000 }] }));
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        // Budget atteint (comme T-54 d'AGE) : retenue, drapeau, question de budget.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "spent_add": 526000, "flag": "interrupted", "activity": "Budget atteint" }));
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, json!({ "kind": "budget", "title": "T-1 a atteint son budget", "task": "T-1", "actions": [] }));
        assert_eq!(resumed_tasks(&s, &[TaskId(1)]), vec![], "la question attend : rien ne repart seul");
        j.call(&mut s, Actor::System, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": tools::EXPIRED }));
        // Le manager lève le drapeau à ta demande et la remet en file.
        j.call(&mut s, Actor::Manager, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "ready", "clear_flag": true }));
        assert_eq!(resumed_tasks(&s, &[TaskId(1)]), vec![(TaskId(1), 76000 + 225000)]);
    }

    #[test]
    fn a_task_removed_from_the_plan_is_not_launched() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let task = |key: &str| json!({ "key": key, "title": key, "brief": "…", "role": "implementer", "budget": 100000 });
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a"), task("b")] }));
        let (asks, _) = plan_proposals(&s, None, &Rates::of(&s.costs));
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, asks[0].clone());
        j.call(&mut s, Actor::Human, tools::TASK_UPDATE, json!({ "task": "T-2", "close": "Retirée du plan par toi" }));
        let (asks, stale) = plan_proposals(&s, None, &Rates::of(&s.costs));
        assert_eq!(stale.len(), 1, "l'ancienne version du plan se retire");
        assert_eq!(asks[0]["facts"][0]["text"], json!("T-1"), "la nouvelle ne propose plus que T-1");
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        assert!(startable(&s, &s.tasks[&TaskId(1)]));
        assert!(!startable(&s, &s.tasks[&TaskId(2)]), "retirée : jamais lancée");
        // Retirer une tâche n'est pas lancer le plan : le suivant attend toujours l'humain.
        let mut fresh = ProjectState::default();
        let mut k = Journal { seq: 0, at: 1_000 };
        k.call(&mut fresh, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "y" }));
        k.record(&mut fresh, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        k.call(&mut fresh, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a"), task("b")] }));
        k.call(&mut fresh, Actor::Human, tools::TASK_UPDATE, json!({ "task": "T-2", "close": "Retirée du plan par toi" }));
        assert!(!chains(&fresh, IntentId(1)), "rien n'est lancé : le plan attend toujours ton feu vert");
    }

    #[test]
    fn a_stopped_task_waits_for_relaunch_even_after_a_restart() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        j.call(&mut s, Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
        // Ce que fait stop_task, puis la fin de la session arrêtée.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "flag": "interrupted", "activity": "Arrêtée à ta demande" }));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "ready", "release_agent": true }));
        assert!(!startable(&s, &s.tasks[&TaskId(1)]), "le drapeau est dans le journal : un redémarrage ne la relance pas");
        // Ce que fait retry_task.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "clear_flag": true, "release_agent": true, "stage": "ready", "activity": "Relancée" }));
        assert!(startable(&s, &s.tasks[&TaskId(1)]));
    }

    #[test]
    fn a_manager_turn_cut_by_a_restart_is_handed_back() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Ajoute les pluriels" }));
        // Le manager a lu le fil, puis Atlas Editor a été fermé avant sa réponse.
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        assert!(!s.intents[&IntentId(1)].awaits_manager());
        assert_eq!(cut_turns(&s), vec![(IntentId(1), 0)]);
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 0 });
        assert!(s.intents[&IntentId(1)].awaits_manager(), "rendu : il répondra au prochain tour");
        // Un échec du manager attend déjà ta réponse : rien n'est rendu en douce.
        j.record(&mut s, EventKind::IntentRead { intent: IntentId(1), upto: 1 });
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, json!({ "kind": "fail", "title": "Le manager n’a pas répondu", "intent": "I-1", "actions": [] }));
        assert_eq!(cut_turns(&s), Vec::new());
    }

    #[test]
    fn the_checks_come_before_the_reviewer() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let step = |s: &ProjectState, head: &str| review_step(s, &s.tasks[&TaskId(1)], true, false, Some(head), false);
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "agent": "t-1" }));
        // Sans vérifications acceptées : directement la relecture.
        assert_eq!(step(&s, "c1"), ReviewStep::StartReview);

        j.call(&mut s, Actor::Human, tools::CHECKS_SET, json!({ "tests": "npm test" }));
        assert_eq!(step(&s, "c1"), ReviewStep::RunChecks);
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "tests", "state": "running" }] }));
        assert_eq!(step(&s, "c1"), ReviewStep::Wait);

        // Les tests échouent : la session reprend avec leur sortie.
        j.checked(&mut s, "c1", false);
        assert_eq!(step(&s, "c1"), ReviewStep::SendBackChecks);
        let feedback = pending_feedback(&s, TaskId(1)).unwrap();
        assert_eq!(feedback.from, FROM_ZYVRO);
        assert!(feedback.text.contains("tests (`npm test`) : en échec"), "{}", feedback.text);

        // Revenue sans nouveau commit : on revérifie ; second échec, l'humain tranche.
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "ready", "gates": [{ "gate": "tests", "state": "pending" }] }));
        j.call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review" }));
        assert_eq!(step(&s, "c1"), ReviewStep::RunChecks);
        j.checked(&mut s, "c1", false);
        assert_eq!(check_rounds(&s, TaskId(1)), MAX_CHECK_ROUNDS);
        assert_eq!(step(&s, "c1"), ReviewStep::AskHuman);

        // Un nouveau commit vérifié avec succès : place à la relecture croisée.
        assert_eq!(step(&s, "c2"), ReviewStep::RunChecks, "l'ancien passage ne vaut pas pour c2");
        j.checked(&mut s, "c2", true);
        assert_eq!(step(&s, "c2"), ReviewStep::StartReview);
        assert_eq!(pending_feedback(&s, TaskId(1)), None);
        // Un passage réussi n'efface pas la relecture : elle vient ensuite, et c'est elle qu'on lit.
        let prompt = reviewer_prompt(&s.tasks[&TaskId(1)], "", None, s.check_runs[&TaskId(1)].last(), "");
        assert!(prompt.contains("Vérifications lancées par Atlas Editor sur ce commit : tests réussi (npm test)"), "{prompt}");
    }

    #[test]
    fn the_human_answers_the_checks_question_not_the_manager() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::System, tools::ASK_HUMAN, json!({
            "kind": "perm_shell", "title": "Vérifier ?",
            "facts": [{ "label": "Tests", "text": "npm test" }],
            "actions": [{ "id": action_id("use", CHECKS_TARGET), "label": "Oui" }, { "id": action_id("none", CHECKS_TARGET), "label": "Non" }]
        }));
        let by_manager = tools::execute(&s, &Actor::Manager, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "use/checks" }), 2_000);
        assert!(matches!(by_manager, Err(tools::ToolError::Forbidden(_))));
    }

    #[test]
    fn the_reviewer_reads_the_brief_and_the_diff() {
        let task = Task {
            id: TaskId(5),
            intent: IntentId(5),
            title: "Ajouter NOTES.md".into(),
            brief: "Une seule ligne.".into(),
            role: zyvro_core::work::Role::Implementer,
            lane: Lane::Subscription,
            budget: 150_000,
            spent: 0,
            depends_on: Vec::new(),
            stage: Stage::Review,
            flag: None,
            gates: Default::default(),
            agent: Some("t-5".into()),
            activity: Some("Vérifications du projet en cours".into()),
            summary: Some("NOTES.md ajouté".into()),
            report: None,
            closed: None,
            model: None,
            effort: None,
            choice_why: None,
            touches: Vec::new(),
            created_at: 0,
            updated_at: 0,
        };
        let diff = "diff --git a/NOTES.md b/NOTES.md\nnew file mode 100644\n--- /dev/null\n+++ b/NOTES.md\n@@ -0,0 +1,2 @@\n+Bienvenue !\n+Deuxième ligne\n";
        let prompt = reviewer_prompt(&task, diff, None, None, "Aucune entrée du savoir du projet ne semble s’appliquer.");
        assert!(prompt.contains("Brief du manager :\nUne seule ligne."));
        assert!(prompt.contains("(1 fichier, +2 −0)") || prompt.contains("+2"), "{prompt}");
        assert!(prompt.contains("+Deuxième ligne"));
        assert!(prompt.contains("task \"T-5\""));
        assert!(prompt.contains("Compte rendu de la session : NOTES.md ajouté"));
        let long = format!("{diff}{}", "+x\n".repeat(40_000));
        assert!(reviewer_prompt(&task, &long, None, None, "").contains("diff tronqué"));
    }

    #[test]
    fn an_interrupted_session_finds_its_conversation_again() {
        let root = std::env::temp_dir().join(format!("zyvro-conversation-{}", now_ms()));
        let logs = root.join(DATA_DIR).join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let line = |id: &str| format!("{{\"type\":\"system\",\"subtype\":\"hook_started\",\"session_id\":\"{id}\"}}
{{\"type\":\"assistant\"}}
");
        std::fs::write(logs.join("session-T-3-100.jsonl"), line("ancienne")).unwrap();
        std::fs::write(logs.join("session-T-3-200.jsonl"), line("derniere")).unwrap();
        std::fs::write(logs.join("session-T-30-300.jsonl"), line("autre-tache")).unwrap();
        std::fs::write(logs.join("review-T-3-400.jsonl"), line("relecteur")).unwrap();
        assert_eq!(last_conversation(&root, TaskId(3)).as_deref(), Some("derniere"));
        assert_eq!(last_conversation(&root, TaskId(4)), None);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn what_one_project_sees_of_the_subscription_counts_for_all() {
        let limit = |percent: u8, at: u64| UsageLimit {
            provider: Provider::Claude,
            window: "seven_day".into(),
            percent,
            resets_at: Some(9_000_000),
            status: "allowed".into(),
            observed_at: at,
        };
        assert!(teaches(None, &limit(40, 10)), "rien de connu");
        assert!(teaches(Some(&limit(40, 10)), &limit(97, 20)), "plus récent et différent");
        assert!(!teaches(Some(&limit(97, 20)), &limit(40, 10)), "plus ancien : ne fait pas reculer");
        assert!(!teaches(Some(&limit(97, 20)), &limit(97, 30)), "la même chose : rien à journaliser");
        share_limits(&[limit(50, 100)]);
        share_limits(&[limit(20, 50)]);
        let shared = SHARED_LIMITS.lock().unwrap().clone();
        assert!(shared.iter().any(|l| l.percent == 50), "la plus récente reste : {shared:?}");
    }

    #[test]
    fn action_ids_carry_their_target() {
        assert_eq!(action_id("retry", TaskId(4)), "retry/T-4");
        let (verb, target) = action_id("drop", IntentId(2)).split_once('/').map(|(a, b)| (a.to_owned(), b.to_owned())).unwrap();
        assert_eq!(verb, "drop");
        assert_eq!(target.parse::<IntentId>(), Ok(IntentId(2)));
    }

    #[test]
    fn claude_readers_read_but_never_write() {
        let allowed = reader_allowed_tools();
        assert!(allowed.iter().any(|t| t == "mcp__zyvro"), "ses outils Atlas Editor");
        assert!(allowed.iter().any(|t| t == "Bash(git log:*)") && allowed.iter().any(|t| t == "PowerShell(Get-Content:*)"));
        for write in READER_DENIED_TOOLS {
            assert!(!allowed.iter().any(|t| t == write), "{write} lui est refusé");
        }
        assert!(!allowed.iter().any(|t| t.contains("git commit") || t.contains("git merge") || t.contains("git add")), "Git en lecture seulement");
    }

    #[test]
    fn prompts_name_the_work() {
        let task = Task {
            id: TaskId(7),
            intent: IntentId(1),
            title: "Ajouter HELLO.md".into(),
            brief: "Créer HELLO.md.".into(),
            role: zyvro_core::work::Role::Implementer,
            lane: Lane::Subscription,
            budget: 200_000,
            spent: 0,
            depends_on: Vec::new(),
            stage: Stage::Ready,
            flag: None,
            gates: Default::default(),
            agent: None,
            activity: None,
            summary: None,
            report: None,
            closed: None,
            model: None,
            effort: None,
            choice_why: None,
            touches: vec!["HELLO.md".into()],
            created_at: 0,
            updated_at: 0,
        };
        assert!(session_rules(&task, &Checks::default(), None, "").contains("zyvro/T-7"));
        assert!(session_rules(&task, &Checks::default(), None, "").contains("ta tâche modifie : HELLO.md."));
        let map = ProjectMap { text: "src/ : le code".into(), by: Actor::Manager, at: 0, note: None, version: 3 };
        assert!(session_rules(&task, &Checks::default(), Some(&map), "").ends_with("Carte du projet (version 3, écrite par Manager) :\nsrc/ : le code"));
        let said = |text: &str, from: Actor| zyvro_core::work::Message { from, text: text.into(), at: 0 };
        let intent = Intent {
            id: IntentId(1),
            text: "Ajoute HELLO.md".into(),
            author: Actor::Human,
            status: IntentStatus::Proposed,
            created_at: 0,
            tasks: vec![TaskId(7)],
            messages: vec![said("Ajoute HELLO.md", Actor::Human), said("Une tâche suffit.", Actor::Manager), said("En anglais.", Actor::Human)],
            manager_read: 3,
            finished_at: None,
            name: None,
            named_by: None,
            milestone: None,
            budget: None,
        };
        let prompt = manager_prompt(&intent, "- T-7 · Proposée · Ajouter HELLO.md", None, None, "", "", "");
        assert!(prompt.ends_with("Pas encore de carte du projet."));
        assert!(prompt.contains("[Humain] Ajoute HELLO.md\n\n[Toi (manager)] Une tâche suffit.\n\n[Humain] En anglais."), "{prompt}");
        assert!(prompt.contains("Intention I-1 (plan proposé)."));
        assert!(prompt.contains("intent \"I-1\""));
        assert!(prompt.starts_with("Tu es le manager d’Atlas Editor, dans un atelier où"));
        // Sans nom, il en donne un ; nommée, on ne le lui redemande pas.
        assert!(prompt.contains("7. Cette intention n’a pas encore de titre : donne-lui-en un avec zyvro_intent_update (intent \"I-1\", title)"), "{prompt}");
        let named = Intent { name: Some("Fichier HELLO".into()), named_by: Some(Actor::Human), ..intent.clone() };
        let prompt = manager_prompt(&named, "", None, None, "", "", "");
        assert!(prompt.contains("Intention I-1 « Fichier HELLO » (plan proposé).") && !prompt.contains("pas encore de titre"), "{prompt}");
        assert!(manager_prompt(&intent, "", None, Some(&map), "", "", "").contains("Pars de la carte du projet"));
        let checks = Checks { build: None, tests: Some("npm test".into()), format: None, after_merge: None };
        assert!(session_rules(&task, &checks, None, "").contains("pas les barrières tests : Atlas Editor lance lui-même"));
        assert!(allowed_tools(&checks, &Policy::default()).contains(&"Bash(npm test:*)".to_owned()));
        let policy = Policy { allowed_commands: vec!["cargo clippy".into(), "npm test".into()], ..Policy::default() };
        let tools = allowed_tools(&checks, &policy);
        assert!(tools.contains(&"PowerShell(cargo clippy:*)".to_owned()));
        assert_eq!(tools.iter().filter(|t| t.as_str() == "Bash(npm test:*)").count(), 1, "sans doublon");
        let kage = Checks { build: None, tests: Some("cargo xtask gate {packages}".into()), format: None, after_merge: None };
        let kage_tools = allowed_tools(&kage, &Policy::default());
        assert!(kage_tools.contains(&"Bash(cargo xtask gate:*)".to_owned()));
        // Vu sur kage : `cargo test -p …` et `cat`/`ls` demandaient chacun l'humain.
        for t in ["Bash(cargo test:*)", "PowerShell(cargo test:*)", "Bash(cat:*)", "Bash(tail:*)", "PowerShell(Select-Object:*)"] {
            assert!(kage_tools.contains(&t.to_owned()), "{t}");
        }
        assert!(!kage_tools.iter().any(|t| t.contains("npm")), "pas la chaîne d’un autre projet");
        assert!(session_rules(&task, &kage, None, "").contains("{packages} : -p suivi du nom"));
        assert!(session_prompt(&task, None).starts_with("Tâche T-7 : Ajouter HELLO.md"));
    }
}
