//! L'orchestrateur : il lance les agents quand il y a du travail.
//!
//! - Une intention ouverte → le manager (Codex CLI, forfait ChatGPT) la
//!   découpe en tâches via `zyvro_plan_commit`, puis s'arrête.
//! - Une tâche prête, dépendances satisfaites → une session Claude Code dans
//!   un worktree Git dédié (`zyvro/T-n`), qui rend compte par les outils Zyvro.
//!
//! Sobre en mémoire : un agent n'existe que le temps de son travail, le
//! nombre de sessions simultanées est plafonné (une session Claude Code pèse
//! plusieurs centaines de Mo), et leurs journaux vont sur disque, pas en
//! mémoire. Tout tourne sur le thread tokio du serveur MCP.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

use zyvro_core::checks::{CheckRun, Checks, MAX_CHECK_ROUNDS};
use zyvro_core::cost::{Provider, QUOTA_ASK_PERCENT, Run, RunOutcome, RunRole, Tokens, UsageLimit};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::diff::{DiffStats, parse_unified};
use zyvro_core::event::EventKind;
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::knowledge::{self as kn, KnowledgeKind, ProjectMap};
use zyvro_core::review::{AgentReview, MAX_REVIEW_ROUNDS, Verdict};
use zyvro_core::text::{format_duration, format_moment};
use zyvro_core::tools;
use zyvro_core::work::{GateKind, GateState, Intent, IntentStatus, Lane, Stage, Task};
use zyvro_core::{Actor, ProjectState};

use crate::checks::{self as check_runner, CHECK_TIMEOUT};
use crate::engine::{DATA_DIR, Engine, local_offset_minutes, now_ms};
use crate::git::{self, MergeOutcome};
use crate::mcp::{McpAccess, McpServer};

/// Réglages du lancement des agents.
#[derive(Clone, Debug)]
pub struct AgentsConfig {
    pub codex: String,
    pub claude: String,
    /// Sessions Claude Code simultanées au plus.
    pub max_sessions: usize,
    /// Modèle des sessions (alias Claude Code : « sonnet », « opus »…).
    pub session_model: String,
    /// Lancer des agents ; `ZYVRO_AGENTS=off` les coupe au démarrage.
    pub enabled: bool,
    /// Relecture croisée par Codex avant l'humain ; `ZYVRO_REVIEW=off` la coupe.
    pub cross_review: bool,
    /// Une commande de vérification au plus (`ZYVRO_CHECK_TIMEOUT`, en minutes).
    pub check_timeout: std::time::Duration,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        let env = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
        Self {
            codex: env("ZYVRO_CODEX").unwrap_or_else(|| "codex".into()),
            claude: env("ZYVRO_CLAUDE").unwrap_or_else(|| "claude".into()),
            max_sessions: env("ZYVRO_MAX_SESSIONS").and_then(|v| v.parse().ok()).unwrap_or(2),
            session_model: env("ZYVRO_SESSION_MODEL").unwrap_or_else(|| "sonnet".into()),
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
    pub name: String,
    /// Intention ou tâche portée (« I-3 », « T-12 »).
    pub target: String,
    pub title: String,
    pub started_at: u64,
    /// Jetons consommés par ce lancement.
    pub tokens: u64,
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
    /// Intentions que le manager n'a pas su découper : en attente de l'humain.
    failed_intents: HashSet<IntentId>,
    /// Tâches arrêtées (budget, échec) : pas de relance sans l'humain.
    held_tasks: HashSet<TaskId>,
    /// Décisions de Zyvro dont la réponse a déjà été appliquée.
    handled: HashSet<DecisionId>,
    /// Conversation Claude Code de chaque tâche, pour reprendre plutôt que recommencer.
    conversations: BTreeMap<TaskId, String>,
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
}

struct Inner {
    engine: Arc<Engine>,
    mcp: McpAccess,
    config: AgentsConfig,
    git: bool,
    book: Mutex<Book>,
    /// Une seule fusion à la fois dans le projet.
    merging: tokio::sync::Mutex<()>,
    /// Une seule vérification à la fois : un build ou des tests occupent la machine.
    checking: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct Orchestrator {
    inner: Arc<Inner>,
    runtime: tokio::runtime::Handle,
}

impl Orchestrator {
    /// Démarre l'orchestrateur sur le runtime du serveur MCP.
    pub fn start(engine: Arc<Engine>, mcp: &McpServer, config: AgentsConfig) -> Self {
        let git = engine.root().join(".git").exists();
        let book = Book { paused: !config.enabled, ..Book::default() };
        let inner = Arc::new(Inner {
            engine,
            mcp: mcp.access(),
            config,
            git,
            book: Mutex::new(book),
            merging: tokio::sync::Mutex::new(()),
            checking: tokio::sync::Mutex::new(()),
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

    /// Relit les limites du forfait Codex (environ une seconde, sans rien consommer).
    pub fn refresh_codex_limits(&self) {
        self.runtime.spawn(self.inner.clone().read_codex_limits());
    }

    /// Une lecture des limites de Codex est en cours ; l'échec de la dernière,
    /// s'il y en a un ; l'heure de la dernière lecture réussie.
    pub fn codex_limits_status(&self) -> (bool, Option<String>, Option<u64>) {
        let book = self.inner.book();
        (book.codex_reading, book.codex_error.clone(), book.codex_read_at)
    }

    pub fn agents(&self) -> Vec<AgentInfo> {
        let book = self.inner.book();
        book.manager.iter().chain(book.sessions.values()).chain(book.reviewers.values()).map(|r| r.info.clone()).collect()
    }

    pub fn paused(&self) -> bool {
        self.inner.book().paused
    }

    /// Suspend ou reprend le lancement des agents (ceux qui travaillent continuent).
    pub fn set_paused(&self, paused: bool) {
        self.inner.book().paused = paused;
        self.inner.engine.poke();
    }

    pub fn config(&self) -> &AgentsConfig {
        &self.inner.config
    }

    /// Les sessions exigent un dépôt Git : chacune travaille dans son worktree.
    pub fn sessions_possible(&self) -> bool {
        self.inner.git
    }

    /// Arrête tous les agents (fermeture de Zyvro).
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

/// Une réponse de Zyvro encodée dans l'identifiant de l'action : « verbe/cible ».
fn action_id(verb: &str, target: impl std::fmt::Display) -> String {
    format!("{verb}/{target}")
}

impl Inner {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn system(&self, tool: &str, input: Value) -> Option<Value> {
        self.engine.call(&Actor::System, tool, input).ok()
    }

    /// Journalise un lancement terminé et ce qu'il a consommé.
    fn record_run(&self, run: Run) {
        let _ = self.engine.record(vec![EventKind::RunRecorded { run }]);
    }

    /// Journalise les limites rapportées par une CLI, seulement si elles ont changé.
    fn observe_limits(&self, limits: &[UsageLimit]) {
        let fresh: Vec<EventKind> = self.engine.read(|s| {
            limits
                .iter()
                .filter(|l| s.costs.limit(l.provider, &l.window).is_none_or(|known| !known.same_as(l)))
                .map(|l| EventKind::UsageObserved { limit: l.clone() })
                .collect()
        });
        let _ = self.engine.record(fresh);
    }

    /// Peut-on lancer une session Claude Code de plus ? Non si une limite de
    /// l'abonnement est atteinte ; au-delà de 90 %, seulement si l'humain l'a
    /// accepté pour cette fenêtre (la question lui est posée une fois).
    fn claude_allows_sessions(&self, ready: usize) -> bool {
        let waiting = match ready {
            1 => "1 tâche prête à lancer".to_owned(),
            n => format!("{n} tâches prêtes à lancer"),
        };
        self.quota(Provider::Claude, &waiting) == QuotaGate::Open
    }

    /// Ce que le forfait d'un fournisseur permet ; pose la question à l'humain
    /// au-delà du seuil (une fois par fenêtre). Jamais `Ask` en retour : une
    /// question posée donne `Pending`.
    fn quota(&self, provider: Provider, waiting: &str) -> QuotaGate {
        let now = now_ms();
        let (gate, stale) = self.engine.read(|s| quota_gate(s, provider, now));
        for (id, why) in stale {
            self.engine.expire(id, why);
        }
        match gate {
            QuotaGate::Ask(limit) => {
                self.ask_quota(&limit, waiting, now);
                QuotaGate::Pending
            }
            other => other,
        }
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

    fn ask_quota(&self, limit: &UsageLimit, waiting: &str, now: u64) {
        let key = limit.key();
        let reset = limit.resets_at.map_or_else(
            || "inconnue".to_owned(),
            |r| format!("{} (dans {})", format_moment(r, now, local_offset_minutes()), format_duration(r.saturating_sub(now))),
        );
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "quota",
                "title": format!("Limite {} ({}) à {} %", limit.provider.label(), limit.window_label(), limit.percent),
                "body": match limit.provider {
                    Provider::Claude => "Chaque session Claude Code consomme cette limite ; une fois atteinte, les sessions échouent jusqu’à sa réinitialisation. Les sessions en cours continuent ; Zyvro attend ta réponse pour en lancer d’autres.",
                    Provider::Codex => "Le manager et le relecteur (Codex) consomment cette limite de ton forfait ChatGPT, comme ton propre usage de Codex ; une fois atteinte, ils ne peuvent plus travailler jusqu’à sa réinitialisation. Zyvro attend ta réponse pour les relancer.",
                },
                "facts": [
                    { "label": "Utilisation", "text": format!("{} % de la limite {}", limit.percent, limit.window_label()) },
                    { "label": "Réinitialisation", "text": reset },
                    { "label": "En attente", "text": waiting }
                ],
                "actions": [
                    { "id": action_id("go", &key), "label": "Continuer jusqu’à la limite", "key": "C", "variant": "primary" },
                    { "id": action_id("wait", &key), "label": "Attendre la réinitialisation", "key": "W", "variant": "secondary" }
                ]
            }),
        );
    }

    /// La note sur les limites que le manager doit connaître pour découper.
    fn limits_note(&self) -> Option<String> {
        let now = now_ms();
        let limit = self.engine.read(|s| s.costs.tightest(Provider::Claude, now).cloned())?;
        (limit.percent >= 80).then(|| {
            let reset = limit.resets_at.map_or_else(String::new, |r| format!(", réinitialisée dans {}", format_duration(r.saturating_sub(now))));
            format!(
                "Attention : la limite {} de l’abonnement Claude, que consomment les sessions, est à {} %{reset}. Découpe au plus juste : peu de tâches, budgets serrés.",
                limit.window_label(),
                limit.percent
            )
        })
    }

    async fn run(self: Arc<Self>) {
        // Le journal de Zyvro n'a rien à faire dans les commits du projet, même
        // avant la première session.
        if self.git {
            exclude_data_dir(self.engine.root()).await;
        }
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

        let mut changes = self.engine.changes();
        loop {
            self.tick();
            if changes.next().await.is_none() {
                break;
            }
        }
    }

    /// Tâches restées « en cours » après un arrêt de Zyvro : elles redeviennent prêtes.
    fn recover_orphans(&self) {
        let orphans: Vec<TaskId> = self.engine.read(|s| {
            s.tasks
                .values()
                .filter(|t| t.agent.is_some() && matches!(t.stage, Stage::Running | Stage::Verifying))
                .map(|t| t.id)
                .collect()
        });
        for task in orphans {
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task, "stage": "ready", "release_agent": true, "activity": "Reprise : Zyvro avait été fermé pendant la session" }),
            );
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
        self.apply_system_answers();
        if self.git {
            self.maybe_propose_checks();
        }
        // Les revues continuent même quand les lancements sont suspendus.
        if self.git {
            self.advance_reviews();
        }
        if self.book().paused {
            return;
        }
        self.maybe_start_manager();
        if self.git {
            self.maybe_start_sessions();
        }
    }

    /// Applique les réponses de l'humain aux décisions posées par Zyvro.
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
                    "retry" => {
                        self.book().failed_intents.remove(&intent);
                    }
                    "drop" => {
                        self.system(tools::INTENT_UPDATE, json!({ "intent": intent, "status": "dropped" }));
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
                        drop(book);
                        self.system(
                            tools::TASK_UPDATE,
                            json!({ "task": task, "clear_flag": true, "release_agent": true, "stage": "ready", "activity": "Relancée à ta demande" }),
                        );
                    }
                    "stop" => {
                        self.book().held_tasks.insert(task);
                        self.system(tools::TASK_UPDATE, json!({ "task": task, "release_agent": true, "activity": "Arrêtée à ta demande" }));
                    }
                    // Revue : l'humain approuve, Zyvro fusionne.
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
                    _ => {}
                }
            }
        }
    }

    /// Propose une fois à l'humain les commandes de vérification devinées dans
    /// le dépôt ; rien ne tourne sans son accord.
    fn maybe_propose_checks(&self) {
        // Des vérifications choisies (réglages, outil) rendent la proposition sans objet.
        let stale: Vec<DecisionId> = self.engine.read(|s| {
            if s.checks.is_none() {
                return Vec::new();
            }
            s.open_decisions().filter(|d| d.actions.iter().any(|a| a.id == action_id("use", CHECKS_TARGET))).map(|d| d.id).collect()
        });
        for id in stale {
            self.engine.expire(id, "Remplacée par les vérifications que tu as choisies.");
        }
        {
            let mut book = self.book();
            if book.checks_probed {
                return;
            }
            book.checks_probed = true;
        }
        let known = self.engine.read(|s| {
            s.checks.is_some() || s.decisions.values().any(|d| d.actions.iter().any(|a| a.id == action_id("use", CHECKS_TARGET)))
        });
        if known {
            return;
        }
        let detected = check_runner::detect_in(self.engine.root());
        if detected.is_empty() {
            return;
        }
        let facts: Vec<Value> = detected.commands().iter().map(|(gate, cmd)| json!({ "label": check_label(*gate), "text": cmd })).collect();
        self.system(
            tools::ASK_HUMAN,
            json!({
                "kind": "perm_shell",
                "title": "Vérifier chaque tâche avec les commandes du projet ?",
                "body": "Zyvro les lancerait lui-même sur la branche de chaque tâche, avant toute relecture : une session qui casse le build ou les tests reprend son travail sans te déranger. Elles exécutent le code écrit par les sessions, dans leur worktree ; les sessions pourront aussi les lancer sans te demander.",
                "facts": facts,
                "actions": [
                    { "id": action_id("use", CHECKS_TARGET), "label": "Lancer ces vérifications", "key": "A", "variant": "primary" },
                    { "id": action_id("none", CHECKS_TARGET), "label": "Pas de vérifications", "key": "N", "variant": "secondary" }
                ]
            }),
        );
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
                book.paused,
                book.reviewers.len(),
            )
        };
        let cross_review = self.config.cross_review;
        let (candidates, checks_on): (Vec<TaskId>, bool) = self.engine.read(|s| {
            let candidates = s
                .tasks_in(Stage::Review)
                .filter(|t| !running.contains(&t.id))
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
                    (t.clone(), review_step(s, t, cross_review, skipped.contains_key(&t.id), head.as_deref()))
                })
                .collect()
        });
        let mut free = MAX_REVIEWERS.saturating_sub(reviewers);
        let mut codex: Option<QuotaGate> = None;
        for (task, step) in steps {
            match step {
                ReviewStep::Wait => {}
                ReviewStep::RunChecks => {
                    if !paused && !self.book().checking.contains(&task.id) {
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
                            "gates": failed,
                            "activity": "Les vérifications du projet échouent : la session reprend avec leur sortie"
                        }),
                    );
                }
                ReviewStep::StartReview => {
                    if paused || free == 0 || self.book().reviewers.contains_key(&task.id) {
                        continue;
                    }
                    // Le relecteur tourne sur le forfait Codex.
                    let gate = codex.get_or_insert_with(|| self.quota(Provider::Codex, &format!("la relecture de {}", task.id)));
                    match gate {
                        QuotaGate::Open => {
                            free -= 1;
                            self.start_reviewer(task);
                        }
                        QuotaGate::Pending | QuotaGate::Ask(_) => {}
                        QuotaGate::Hold => {
                            // Limite atteinte ou attente choisie : tu relis sans le relecteur.
                            self.book().review_skipped.insert(
                                task.id,
                                "la limite Codex est atteinte, ou tu as choisi d’attendre sa réinitialisation".to_owned(),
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
                            "gates": [{ "gate": "review", "state": "pending" }],
                            "activity": "Le relecteur demande des changements : la session reprend avec ses remarques"
                        }),
                    );
                }
                ReviewStep::AskHuman => {
                    let skipped = skipped.get(&task.id).cloned();
                    self.ask_review(&task, skipped);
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
                    "body": task.activity.clone().unwrap_or_default(),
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
        let root = self.engine.root().to_path_buf();
        let head = {
            let root = root.clone();
            let id = task.id;
            tokio::task::spawn_blocking(move || git::branch_head(&root, id)).await.ok().flatten()
        };
        let run = match head {
            None => None,
            Some(commit) => Some(match prepare_worktree(&root, task.id).await {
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
                            output: format!("le worktree n’a pas pu être préparé : {e}"),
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
        self.book().checking.remove(&task.id);
        self.engine.poke();
    }

    fn start_reviewer(self: &Arc<Self>, task: Task) {
        let (stop_tx, stop_rx) = oneshot::channel();
        self.book().reviewers.insert(
            task.id,
            Running {
                info: AgentInfo {
                    kind: AgentKind::Reviewer,
                    name: reviewer_name(task.id),
                    target: task.id.to_string(),
                    title: task.title.clone(),
                    started_at: now_ms(),
                    tokens: 0,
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
        tokio::spawn(async move { this.run_reviewer(task, stop_rx).await });
    }

    /// Un relecteur Codex, en lecture seule dans le worktree de la tâche, qui
    /// rend son verdict par `zyvro_review_submit`.
    async fn run_reviewer(self: Arc<Self>, task: Task, stop: oneshot::Receiver<()>) {
        let started_at = now_ms();
        let name = reviewer_name(task.id);
        let root = self.engine.root().to_path_buf();
        let worktree = git::worktree_dir(&root, task.id);
        let workdir = if worktree.exists() { worktree } else { root.clone() };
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
                let mut cmd = Command::new(&self.config.codex);
                cmd.args(["exec", "--json", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C"])
                    .arg(&workdir)
                    .arg("-c")
                    .arg(format!("mcp_servers.zyvro.url=\"{}\"", self.mcp.url()))
                    .arg("-c")
                    .arg("mcp_servers.zyvro.bearer_token_env_var=\"ZYVRO_TOKEN\"")
                    .arg("-c")
                    .arg("mcp_servers.zyvro.default_tools_approval_mode=\"approve\"")
                    .arg("-")
                    .env("ZYVRO_TOKEN", &token)
                    .current_dir(&workdir);
                let log = log_path(&root, &format!("review-{}", task.id));
                let task_id = task.id;
                let outcome = run_agent(cmd, prompt, &log, stop, |line| {
                    let Ok(event) = serde_json::from_str::<Value>(line) else { return LineEffect::None };
                    match event["type"].as_str() {
                        Some("turn.completed") => LineEffect::Turn(Tokens::from_codex(&event["usage"])),
                        Some("item.completed") if event["item"]["type"] == "agent_message" => {
                            LineEffect::Message(event["item"]["text"].as_str().unwrap_or("").to_owned())
                        }
                        _ => LineEffect::None,
                    }
                }, |effect| {
                    if let LineEffect::Turn(t) = effect {
                        self.add_tokens(AgentKind::Reviewer, Some(task_id), t.billable());
                    }
                })
                .await;
                self.mcp.revoke(&token);
                if outcome.error.is_none() {
                    self.record_run(Run {
                        provider: Provider::Codex,
                        role: RunRole::Reviewer,
                        agent: name.clone(),
                        task: Some(task.id.to_string()),
                        intent: Some(task.intent.to_string()),
                        model: outcome.model.clone(),
                        started_at,
                        ended_at: now_ms(),
                        tokens: outcome.usage.unwrap_or_default(),
                        cost_cents: None,
                        turns: None,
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
        tokio::spawn(self.clone().read_codex_limits());
    }

    fn start_merge(self: &Arc<Self>, task: TaskId) {
        let this = self.clone();
        tokio::spawn(async move { this.run_merge(task).await });
    }

    async fn run_merge(self: Arc<Self>, task: TaskId) {
        let _one_at_a_time = self.merging.lock().await;
        let Some(current) = self.engine.read(|s| s.tasks.get(&task).cloned()) else { return };
        if current.stage != Stage::Approved {
            return;
        }
        self.system(tools::TASK_UPDATE, json!({ "task": task, "gates": [{ "gate": "merge", "state": "running" }], "activity": "Fusion en cours" }));
        let root = self.engine.root().to_path_buf();
        let title = current.title.clone();
        let merge_root = root.clone();
        let outcome = tokio::task::spawn_blocking(move || git::merge_task(&merge_root, task, &title))
            .await
            .unwrap_or_else(|e| MergeOutcome::Failed(e.to_string()));

        let ask = |title: String, body: String, facts: Vec<Value>, rework: bool| {
            let mut actions = Vec::new();
            if rework {
                actions.push(json!({ "id": action_id("rework", task), "label": "Confier le conflit à une session", "key": "G", "variant": "primary" }));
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
            );
        };
        let failed_gate = |activity: &str| {
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task, "gates": [{ "gate": "merge", "state": "failed" }], "activity": activity }),
            );
        };

        match outcome {
            MergeOutcome::Merged { commit, into } => {
                self.system(
                    tools::TASK_UPDATE,
                    json!({
                        "task": task,
                        "stage": "merged",
                        "gates": [{ "gate": "merge", "state": "passed" }],
                        "activity": format!("Fusionnée dans {into} ({commit})")
                    }),
                );
                let _ = tokio::task::spawn_blocking(move || git::cleanup_task(&root, task)).await;
            }
            MergeOutcome::Conflict { files, into } => {
                failed_gate(&format!("Conflit avec {into}"));
                ask(
                    format!("{task} entre en conflit avec {into}"),
                    "La fusion a été annulée : rien n’a changé dans le projet. Une session peut intégrer la branche principale dans la sienne et résoudre les conflits.".to_owned(),
                    vec![json!({ "label": "Fichiers en conflit", "text": files.join(", ") })],
                    true,
                );
            }
            MergeOutcome::Dirty { into } => {
                failed_gate(&format!("{into} a des modifications non commitées"));
                ask(
                    format!("{into} a des modifications non commitées"),
                    format!("Zyvro ne fusionne {task} que dans une branche propre. Committe ou mets de côté tes modifications dans le projet, puis réessaie."),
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

    fn maybe_start_manager(self: &Arc<Self>) {
        let intent: Option<Intent> = {
            let book = self.book();
            if book.manager.is_some() {
                return;
            }
            let failed = book.failed_intents.clone();
            drop(book);
            self.engine.read(|s| s.open_intents().find(|i| !failed.contains(&i.id)).cloned())
        };
        let Some(intent) = intent else { return };
        // Le manager tourne sur le forfait Codex : même règle que les sessions sur Claude.
        if self.quota(Provider::Codex, &format!("l’intention {} à découper", intent.id)) != QuotaGate::Open {
            return;
        }
        let (stop_tx, stop_rx) = oneshot::channel();
        self.book().manager = Some(Running {
            info: AgentInfo {
                kind: AgentKind::Manager,
                name: "Manager".into(),
                target: intent.id.to_string(),
                title: intent.text.clone(),
                started_at: now_ms(),
                tokens: 0,
            },
            stop: Some(stop_tx),
        });
        self.engine.poke();
        let note = self.limits_note();
        let this = self.clone();
        tokio::spawn(async move { this.run_manager(intent, note, stop_rx).await });
    }

    fn maybe_start_sessions(self: &Arc<Self>) {
        let candidates: Vec<Task> = {
            let book = self.book();
            let free = self.config.max_sessions.saturating_sub(book.sessions.len());
            if free == 0 {
                return;
            }
            let busy: HashSet<TaskId> = book.sessions.keys().copied().chain(book.held_tasks.iter().copied()).collect();
            drop(book);
            self.engine.read(|s| {
                s.tasks
                    .values()
                    .filter(|t| !busy.contains(&t.id) && startable(s, t))
                    .take(free)
                    .cloned()
                    .collect()
            })
        };
        if candidates.is_empty() || !self.claude_allows_sessions(candidates.len()) {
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
                        name: name.clone(),
                        target: task.id.to_string(),
                        title: task.title.clone(),
                        started_at: now_ms(),
                        tokens: 0,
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

    // ------------------------------------------------------------ manager

    async fn run_manager(self: Arc<Self>, intent: Intent, note: Option<String>, stop: oneshot::Receiver<()>) {
        let started_at = now_ms();
        let token = self.mcp.grant(Actor::Manager);
        let root = self.engine.root().to_path_buf();
        let mut cmd = Command::new(&self.config.codex);
        cmd.args(["exec", "--json", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C"])
            .arg(&root)
            .arg("-c")
            .arg(format!("mcp_servers.zyvro.url=\"{}\"", self.mcp.url()))
            .arg("-c")
            .arg("mcp_servers.zyvro.bearer_token_env_var=\"ZYVRO_TOKEN\"")
            .arg("-c")
            .arg("mcp_servers.zyvro.default_tools_approval_mode=\"approve\"")
            .arg("-")
            .env("ZYVRO_TOKEN", &token)
            .current_dir(&root);
        let log = log_path(&root, &format!("manager-{}", intent.id));
        let map = self.engine.read(|s| s.project_map.clone());
        let knowledge = self.engine.read(|s| knowledge_section(s, &intent.text, KNOWLEDGE_GIVEN));
        let outcome = run_agent(cmd, manager_prompt(&intent, note.as_deref(), map.as_ref(), &knowledge), &log, stop, |line| {
            let Ok(event) = serde_json::from_str::<Value>(line) else { return LineEffect::None };
            match event["type"].as_str() {
                Some("turn.completed") => LineEffect::Turn(Tokens::from_codex(&event["usage"])),
                Some("item.completed") if event["item"]["type"] == "agent_message" => {
                    LineEffect::Message(event["item"]["text"].as_str().unwrap_or("").to_owned())
                }
                _ => LineEffect::None,
            }
        }, |effect| {
            if let LineEffect::Turn(t) = effect {
                self.add_tokens(AgentKind::Manager, None, t.billable());
            }
        })
        .await;
        self.mcp.revoke(&token);
        if outcome.error.is_none() {
            self.record_run(Run {
                provider: Provider::Codex,
                role: RunRole::Manager,
                agent: "Manager".into(),
                task: None,
                intent: Some(intent.id.to_string()),
                model: outcome.model.clone(),
                started_at,
                ended_at: now_ms(),
                tokens: outcome.usage.unwrap_or_default(),
                cost_cents: None,
                turns: None,
                outcome: outcome.run_outcome(),
            });
        }

        let still_open = self.engine.read(|s| s.intents.get(&intent.id).is_some_and(|i| i.status == IntentStatus::Open));
        if still_open && !outcome.stopped {
            self.book().failed_intents.insert(intent.id);
            let why = outcome.last_message.unwrap_or_else(|| match outcome.error {
                Some(e) => format!("Le manager n’a pas pu démarrer : {e}"),
                None => "Le manager s’est arrêté sans engager de plan.".to_owned(),
            });
            self.system(
                tools::ASK_HUMAN,
                json!({
                    "kind": "fail",
                    "title": format!("Le manager n’a pas découpé {}", intent.id),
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
        tokio::spawn(self.clone().read_codex_limits());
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

        let workdir = match prepare_worktree(&root, task.id).await {
            Ok(dir) => dir,
            Err(e) => {
                self.fail_task(&task, &format!("Le worktree n’a pas pu être créé : {e}"), None);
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

        let resume = self.book().conversations.get(&task.id).cloned();
        let checks = self.engine.read(|s| s.checks.clone()).unwrap_or_default();
        let map = self.engine.read(|s| s.project_map.clone());
        let knowledge = self.engine.read(|s| knowledge_section(s, &format!("{} {}", task.title, task.brief), KNOWLEDGE_GIVEN));
        let mut cmd = Command::new(&self.config.claude);
        cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--model"])
            .arg(&self.config.session_model)
            .arg("--strict-mcp-config")
            .arg("--mcp-config")
            .arg(&mcp_file)
            .args(["--permission-mode", "acceptEdits"])
            .args(["--permission-prompt-tool", "mcp__zyvro__zyvro_permission_request"])
            .args(["-n", &format!("Zyvro · {}", task.id)])
            .arg("--append-system-prompt")
            .arg(session_rules(&task, &checks, map.as_ref(), &knowledge))
            .arg("--allowedTools")
            .args(allowed_tools(&checks))
            // Une demande de permission attend l'humain : pas d'abandon après une minute.
            .env("MCP_TOOL_TIMEOUT", "86400000")
            .current_dir(&workdir);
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
        let prompt = match (&resume, feedback) {
            (Some(_), Some(Feedback { from, text })) => format!(
                "{from} sur ton travail : {text}\n\nCorrige dans ton worktree, vérifie, committe sur ta branche, puis repasse la tâche en review."
            ),
            (None, Some(Feedback { from, text })) => format!(
                "{}\n\nUne version précédente est déjà sur ta branche. {from} à prendre en compte : {text}",
                session_prompt(&task)
            ),
            (Some(_), None) => {
                "Reprends la tâche là où tu l’avais laissée : le budget a été relevé. Termine, vérifie, puis rends compte.".to_owned()
            }
            (None, None) => session_prompt(&task),
        };
        let lane = task.lane;
        let this = self.clone();
        let task_id = task.id;
        let outcome = run_agent(cmd, prompt, &log, stop, |line| {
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
        }, |effect| match effect {
            LineEffect::Init { conversation, .. } if !conversation.is_empty() => {
                this.book().conversations.insert(task_id, conversation.clone());
            }
            LineEffect::Limits(limits) => this.observe_limits(limits),
            LineEffect::Usage { message, tokens } => {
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
        })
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

        let spent_now = already + flushed + rest;
        let current = self.engine.read(|s| s.tasks.get(&task.id).cloned());
        let Some(current) = current else {
            finish(&self);
            return;
        };

        if outcome.stopped {
            // Arrêt demandé (fermeture de Zyvro) : la tâche sera reprise.
            self.system(tools::TASK_UPDATE, json!({ "task": task.id, "stage": "ready", "release_agent": true, "activity": "Session interrompue ; elle reprendra" }));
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
            self.system(
                tools::TASK_UPDATE,
                json!({ "task": task.id, "stage": "ready", "release_agent": true, "activity": "Limite Claude atteinte : reprise après sa réinitialisation" }),
            );
        } else if outcome.error.is_some() || outcome.failed {
            let why = outcome.error.or(outcome.last_message).unwrap_or_else(|| "La session s’est arrêtée en erreur.".into());
            self.fail_task(&current, &why, Some(&log));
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

    fn claude_exhausted(&self) -> bool {
        let now = now_ms();
        self.engine.read(|s| s.costs.current(Provider::Claude, now).any(UsageLimit::exhausted))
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
                    { "id": action_id("stop", task.id), "label": "Laisser en l’état", "key": "X", "variant": "danger" }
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
const FROM_ZYVRO: &str = "Retour de Zyvro";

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
                    "ta branche entre en conflit avec la branche principale ({files}). Intègre-la dans ta branche (git merge), résous les conflits en gardant l’intention des deux côtés, vérifie, puis committe."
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

fn check_label(gate: GateKind) -> &'static str {
    match gate {
        GateKind::Build => "Build",
        GateKind::Tests => "Tests",
        _ => "Format",
    }
}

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
}

/// L'étape suivante d'une tâche en revue, sans décision humaine ouverte.
fn review_step(state: &ProjectState, task: &Task, cross_review: bool, skipped: bool, head: Option<&str>) -> ReviewStep {
    if let Some(step) = checks_step(state, task, head) {
        return step;
    }
    if !cross_review || skipped {
        return ReviewStep::AskHuman;
    }
    match task.gates.get(GateKind::Review) {
        GateState::Running => ReviewStep::Wait,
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

fn reviewer_name(task: TaskId) -> String {
    format!("relecture-t-{}", task.0)
}

fn reviewer_prompt(task: &Task, diff: &str, previous: Option<&AgentReview>, checked: Option<&CheckRun>, knowledge: &str) -> String {
    let stats = DiffStats::of(&parse_unified(diff)).label();
    let checked = checked.map_or_else(String::new, |run| {
        let commands: Vec<&str> = run.results.iter().map(|r| r.command.as_str()).collect();
        format!(
            "\nVérifications lancées par Zyvro sur ce commit : {} ({}). Inutile de les relancer.\n",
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
        "Tu es le relecteur de Zyvro, un atelier où des agents IA écrivent le code et où un humain dirige. \
Une session Claude Code vient de terminer la tâche {id} sur la branche zyvro/{id}. Avant que l’humain la relise, tu la relis d’un œil neuf. \
Tu ne modifies rien : tu es en lecture seule, dans le worktree de la tâche.

Tâche {id} : {title}
Brief du manager :
{brief}

Compte rendu de la session : {activity}
{previous}{checked}
Changements de la branche par rapport à la branche principale ({stats}) :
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
        activity = task.activity.as_deref().unwrap_or("aucun"),
    )
}

fn session_name(task: TaskId) -> String {
    format!("t-{}", task.0)
}

/// Outils autorisés d'office : ceux de Zyvro, et Git en lecture et en commit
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

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        s.chars().take(max).collect::<String>() + "…"
    }
}

/// Une tâche qu'une session peut prendre : prête, libre, sans exception, et
/// dont l'intention n'a pas été abandonnée.
fn startable(s: &ProjectState, t: &Task) -> bool {
    t.stage == Stage::Ready
        && t.agent.is_none()
        && s.effective_flag(t).is_none()
        && s.intents.get(&t.intent).is_none_or(|i| i.status != IntentStatus::Dropped)
}

/// La fenêtre de limite qu'une décision « quota » de Zyvro concerne.
fn quota_key(decision: &Decision) -> Option<String> {
    decision.actions.iter().find_map(|a| a.id.split_once('/').map(|(_, key)| key.to_owned()))
}

#[derive(Clone, Debug, PartialEq)]
enum QuotaGate {
    /// Les agents de ce fournisseur peuvent partir.
    Open,
    /// La question est posée : on attend la réponse de l'humain.
    Pending,
    /// Limite atteinte, ou l'humain a choisi d'attendre la réinitialisation.
    Hold,
    /// Au-delà du seuil, sans réponse de l'humain pour cette fenêtre.
    Ask(UsageLimit),
}

/// Ce que le forfait d'un fournisseur permet, d'après les limites observées et
/// les réponses de l'humain ; avec les questions devenues sans objet à clore.
fn quota_gate(s: &ProjectState, provider: Provider, now: u64) -> (QuotaGate, Vec<(DecisionId, &'static str)>) {
    let tightest = s.costs.tightest(provider, now);
    let asking = tightest.filter(|l| !l.exhausted() && l.percent >= QUOTA_ASK_PERCENT);
    let key = asking.map(UsageLimit::key);
    let prefix = format!("{}:", provider.label().to_lowercase());
    // Les questions closes par Zyvro lui-même ne comptent pas comme des réponses.
    let quota: Vec<&Decision> = s
        .decisions
        .values()
        .filter(|d| d.kind == DecisionKind::Quota && d.requested_by == Actor::System)
        .filter(|d| quota_key(d).is_some_and(|k| k.starts_with(&prefix)))
        .filter(|d| d.resolution.as_ref().is_none_or(|r| r.by != Actor::System))
        .collect();
    let why = match tightest {
        Some(l) if l.exhausted() => "La limite est atteinte : Zyvro reprendra à sa réinitialisation.",
        _ => "La limite a été réinitialisée ou est redescendue.",
    };
    let stale = quota.iter().filter(|d| d.is_open() && quota_key(d) != key).map(|d| (d.id, why)).collect();
    let gate = match (tightest, asking) {
        (None, _) => QuotaGate::Open,
        (Some(l), _) if l.exhausted() => QuotaGate::Hold,
        (Some(_), None) => QuotaGate::Open,
        (Some(_), Some(limit)) => match quota.iter().rev().find(|d| quota_key(d) == key) {
            Some(d) => match &d.resolution {
                Some(r) if r.answer.starts_with("go/") => QuotaGate::Open,
                Some(_) => QuotaGate::Hold,
                None => QuotaGate::Pending,
            },
            None => QuotaGate::Ask(limit.clone()),
        },
    };
    (gate, stale)
}

fn log_path(root: &Path, name: &str) -> PathBuf {
    root.join(DATA_DIR).join("logs").join(format!("{name}-{}.jsonl", now_ms()))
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

fn manager_prompt(intent: &Intent, note: Option<&str>, map: Option<&ProjectMap>, knowledge: &str) -> String {
    let mut prompt = format!(
        "Tu es le manager de Zyvro, l’agent chef d’un atelier où des agents IA écrivent le code et où un humain dirige. \
Tu découpes les intentions de l’humain en tâches que des sessions Claude Code exécuteront en parallèle, chacune dans son worktree Git. \
Tu ne codes pas et tu ne modifies aucun fichier. Pour lire le dépôt, sers-toi de tes commandes en lecture seule (lister, lire un fichier, chercher) ; pour agir (plan, questions, savoir, carte du projet), uniquement des outils MCP du serveur « zyvro ».

Procédure, en restant économe (chaque lecture coûte) :
1. Pars de la carte du projet donnée plus bas : elle dit où vivent les choses. N’explore le dépôt (en lecture seule) que pour ce qu’elle ne couvre pas. S’il n’y a pas de carte, ou si elle est fausse ou incomplète pour ce découpage, réécris-la avec zyvro_project_map_update : courte et complète, utile au prochain agent (modules et où vit quoi, fichiers clés, commandes de build et de test, conventions).
2. Le savoir du projet qui semble s’appliquer est donné plus bas : respecte les décisions de l’humain, reprends les conventions dans les briefs. Cherche (zyvro_knowledge_search) seulement ce qui manque.
3. Si un choix revient vraiment à l’humain et bloque le découpage, pose-lui la question avec zyvro_ask_human (au moins deux réponses, une recommandée), puis attends avec zyvro_decision_wait. Sinon, ne le sollicite pas.
4. Engage le plan avec zyvro_plan_commit : des tâches petites et vérifiables (une session chacune), un brief précis (quoi, où, limites, comment vérifier), un rôle, des dépendances seulement quand elles sont réelles pour garder le parallélisme. \
Budget en jetons entiers : une session coûte déjà environ 50000 jetons au démarrage, compte donc 150000 à 400000 pour une petite tâche, jusqu’à 1000000 pour une grosse.
5. N’appelle pas zyvro_task_update après le plan : les sessions rendront compte elles-mêmes. Termine par un résumé d’une ligne.

Intention {} : « {} »",
        intent.id, intent.text
    );
    if let Some(note) = note {
        prompt.push_str("\n\n");
        prompt.push_str(note);
    }
    prompt.push_str("\n\n");
    prompt.push_str(knowledge);
    prompt.push_str("\n\n");
    prompt.push_str(&map_section(map));
    prompt
}

/// Outils accordés d'office aux sessions : Zyvro, Git, et les vérifications
/// du projet que l'humain a acceptées.
fn allowed_tools(checks: &Checks) -> Vec<String> {
    let mut tools: Vec<String> = SESSION_ALLOWED_TOOLS.iter().map(|t| (*t).to_owned()).collect();
    for (_, command) in checks.commands() {
        let prefix = zyvro_core::checks::command_prefix(command);
        tools.push(format!("Bash({prefix}:*)"));
        tools.push(format!("PowerShell({prefix}:*)"));
    }
    tools
}

fn session_rules(task: &Task, checks: &Checks, map: Option<&ProjectMap>, knowledge: &str) -> String {
    let gates = if checks.is_empty() {
        "les barrières build et tests quand tu les lances (running) puis leur résultat (passed ou failed)".to_owned()
    } else {
        let list: Vec<String> = checks.commands().iter().map(|(g, c)| format!("{} : {c}", g.label())).collect();
        format!(
            "pas les barrières {} : Zyvro lance lui-même ces vérifications sur ta branche quand tu passes en review ({}), sur ce qui est commité. Lance-les avant, elles te sont accordées d’office{}",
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
        "Tu es une session de travail de Zyvro, sur la tâche {id}. Tu travailles dans un worktree Git dédié, sur la branche zyvro/{id} : ne touche à rien en dehors de ce dossier.
Rends compte avec l’outil zyvro_task_update (task: \"{id}\") : une ligne d’activité quand tu changes d’étape de travail ; {gates}.
Le savoir du projet qui semble s’appliquer à ta tâche est plus bas ; les décisions de l’humain s’imposent. Avant de redécouvrir autre chose, cherche (zyvro_knowledge_search). Enregistre ce qui servira aux suivants (zyvro_knowledge_record), court et vérifiable ; la structure du dépôt et les commandes vont dans la carte, pas dans le savoir. Si une entrée est fausse ou incomplète, corrige-la (zyvro_knowledge_update) ou retire-la (zyvro_knowledge_retire) plutôt que d’en ajouter une autre.
Ne sollicite l’humain (zyvro_ask_human) que si une décision lui revient vraiment ; sinon décide et avance.
La carte du projet, plus bas, dit où vivent les choses : pars d’elle plutôt que de réexplorer. Si ton travail la rend fausse ou incomplète (module ajouté ou déplacé, fichier clé, commande, convention), réécris-la avec zyvro_project_map_update avant de passer en review.
Quand le travail est fait et vérifié : committe sur ta branche avec un message clair, puis passe la tâche en review avec zyvro_task_update et une activité qui résume le résultat. Si tu ne peux pas aboutir, signale flag failed avec une activité qui dit pourquoi.

{knowledge}

{map}",
        id = task.id,
        map = map_section(map),
    )
}

fn session_prompt(task: &Task) -> String {
    format!("Tâche {} : {}\nRôle : {}\n\n{}", task.id, task.title, task.role.label(), task.brief)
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
    Usage { message: String, tokens: Tokens },
    Message(String),
    Init { conversation: String, model: Option<String> },
    Limits(Vec<UsageLimit>),
    Result { error: bool, cost_usd: Option<f64>, text: String, usage: Option<Tokens>, turns: Option<u32> },
}

#[derive(Default)]
struct Outcome {
    /// Arrêt demandé par Zyvro.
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

/// Lance un agent : la consigne sur l'entrée standard, chaque ligne de sortie
/// copiée dans le journal sur disque puis interprétée.
async fn run_agent(
    mut cmd: Command,
    prompt: String,
    log: &Path,
    mut stop: oneshot::Receiver<()>,
    parse: impl Fn(&str) -> LineEffect,
    mut on_effect: impl FnMut(&LineEffect),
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
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            outcome.error = Some(e.to_string());
            return outcome;
        }
    };
    crate::job::adopt(&child);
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
                    let _ = child.kill().await;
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
    outcome
}

/// Prépare le worktree de la tâche (`.zyvro/worktrees/T-n`, branche `zyvro/T-n`).
async fn prepare_worktree(root: &Path, task: TaskId) -> std::io::Result<PathBuf> {
    let dir = root.join(DATA_DIR).join("worktrees").join(task.to_string());
    if dir.join(".git").exists() {
        return Ok(dir);
    }
    exclude_data_dir(root).await;
    let branch = format!("zyvro/{task}");
    let git = |args: Vec<String>| {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(root).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        cmd
    };
    let path = dir.display().to_string();
    let created = git(vec!["worktree".into(), "add".into(), "-b".into(), branch.clone(), path.clone(), "HEAD".into()]).output().await?;
    if created.status.success() {
        return Ok(dir);
    }
    // La branche existe déjà (essai précédent) : on la reprend.
    let reused = git(vec!["worktree".into(), "add".into(), path, branch]).output().await?;
    if reused.status.success() {
        Ok(dir)
    } else {
        Err(std::io::Error::other(String::from_utf8_lossy(&reused.stderr).trim().to_owned()))
    }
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
    fn the_human_decides_past_ninety_percent() {
        use zyvro_core::event::Event;
        let at = 1_000;
        let mut s = ProjectState::default();
        let mut seq = 0;
        let mut apply = |s: &mut ProjectState, kind: EventKind| {
            seq += 1;
            s.apply(&Event { seq, at, actor: Actor::System, tool: None, kind });
        };
        let limit = |percent: u8, status: &str, resets_at: u64| UsageLimit {
            provider: Provider::Claude,
            window: "seven_day".into(),
            percent,
            resets_at: Some(resets_at),
            status: status.into(),
            observed_at: at,
        };
        let quota_gate = |s: &ProjectState, at| super::quota_gate(s, Provider::Claude, at);
        assert_eq!(quota_gate(&s, at), (QuotaGate::Open, vec![]), "rien d'observé");
        apply(&mut s, EventKind::UsageObserved { limit: limit(70, "allowed", 50_000) });
        assert_eq!(quota_gate(&s, at).0, QuotaGate::Open);

        apply(&mut s, EventKind::UsageObserved { limit: limit(95, "allowed_warning", 50_000) });
        assert_eq!(quota_gate(&s, at).0, QuotaGate::Ask(limit(95, "allowed_warning", 50_000)));

        // La question est posée : on attend la réponse.
        let mut state = s.clone();
        let ask = |state: &ProjectState| {
            let key = limit(95, "", 50_000).key();
            tools::execute(
                state,
                &Actor::System,
                tools::ASK_HUMAN,
                json!({ "kind": "quota", "title": "Limite", "actions": [
                    { "id": action_id("go", &key), "label": "Continuer" },
                    { "id": action_id("wait", &key), "label": "Attendre" }
                ] }),
                at,
            )
            .unwrap()
            .events
        };
        for kind in ask(&state) {
            apply(&mut state, kind);
        }
        assert_eq!(quota_gate(&state, at), (QuotaGate::Pending, vec![]));
        // La question sur Claude ne retient pas Codex.
        assert_eq!(super::quota_gate(&state, Provider::Codex, at), (QuotaGate::Open, vec![]));
        let answer = |state: &ProjectState, by: Actor, answer: &str| {
            tools::execute(state, &by, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": answer }), at).unwrap().events
        };
        let mut wait = state.clone();
        for kind in answer(&wait, Actor::Human, "wait/claude:seven_day:50") {
            apply(&mut wait, kind);
        }
        assert_eq!(quota_gate(&wait, at).0, QuotaGate::Hold);
        let mut go = state.clone();
        for kind in answer(&go, Actor::Human, "go/claude:seven_day:50") {
            apply(&mut go, kind);
        }
        assert_eq!(quota_gate(&go, at).0, QuotaGate::Open);
        // Limite atteinte : plus de session, même acceptée.
        apply(&mut go, EventKind::UsageObserved { limit: limit(100, "rejected", 50_000) });
        assert_eq!(quota_gate(&go, at).0, QuotaGate::Hold);
        // Réinitialisée : la fenêtre n'est plus d'actualité, la question ouverte est close.
        assert_eq!(quota_gate(&state, 50_000), (QuotaGate::Open, vec![(DecisionId(1), "La limite a été réinitialisée ou est redescendue.")]));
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
        let step = |s: &ProjectState| review_step(s, &s.tasks[&TaskId(1)], true, false, None);

        call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        call(&mut s, Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "agent": "t-1" }));
        assert_eq!(step(&s), ReviewStep::StartReview);
        assert_eq!(review_step(&s, &s.tasks[&TaskId(1)], false, false, None), ReviewStep::AskHuman, "relecture coupée");
        assert_eq!(review_step(&s, &s.tasks[&TaskId(1)], true, true, None), ReviewStep::AskHuman, "relecture impossible");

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
        assert_eq!(pending_feedback(&s, TaskId(1)), None);
        assert_eq!(latest_review(&s, TaskId(1)).map(|r| r.verdict), Some(Verdict::Approve));
    }

    /// Un journal d'essai : outils et constats, dans l'ordre, horodatés.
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
    fn an_abandoned_intent_starts_no_session() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        j.call(&mut s, Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "x" }));
        j.call(&mut s, Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000 }] }));
        assert!(startable(&s, &s.tasks[&TaskId(1)]));
        j.call(&mut s, Actor::Human, tools::INTENT_UPDATE, json!({ "intent": "I-1", "status": "dropped" }));
        assert!(!startable(&s, &s.tasks[&TaskId(1)]));
    }

    #[test]
    fn the_checks_come_before_the_reviewer() {
        let mut s = ProjectState::default();
        let mut j = Journal { seq: 0, at: 1_000 };
        let step = |s: &ProjectState, head: &str| review_step(s, &s.tasks[&TaskId(1)], true, false, Some(head));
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
        assert!(prompt.contains("Vérifications lancées par Zyvro sur ce commit : tests réussi (npm test)"), "{prompt}");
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
            activity: Some("NOTES.md ajouté".into()),
            created_at: 0,
            updated_at: 0,
        };
        let diff = "diff --git a/NOTES.md b/NOTES.md\nnew file mode 100644\n--- /dev/null\n+++ b/NOTES.md\n@@ -0,0 +1,2 @@\n+Bienvenue !\n+Deuxième ligne\n";
        let prompt = reviewer_prompt(&task, diff, None, None, "Aucune entrée du savoir du projet ne semble s’appliquer.");
        assert!(prompt.contains("Brief du manager :\nUne seule ligne."));
        assert!(prompt.contains("(1 fichier, +2 −0)") || prompt.contains("+2"), "{prompt}");
        assert!(prompt.contains("+Deuxième ligne"));
        assert!(prompt.contains("task \"T-5\""));
        let long = format!("{diff}{}", "+x\n".repeat(40_000));
        assert!(reviewer_prompt(&task, &long, None, None, "").contains("diff tronqué"));
    }

    #[test]
    fn action_ids_carry_their_target() {
        assert_eq!(action_id("retry", TaskId(4)), "retry/T-4");
        let (verb, target) = action_id("drop", IntentId(2)).split_once('/').map(|(a, b)| (a.to_owned(), b.to_owned())).unwrap();
        assert_eq!(verb, "drop");
        assert_eq!(target.parse::<IntentId>(), Ok(IntentId(2)));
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
            created_at: 0,
            updated_at: 0,
        };
        assert!(session_rules(&task, &Checks::default(), None, "").contains("zyvro/T-7"));
        let map = ProjectMap { text: "src/ : le code".into(), by: Actor::Manager, at: 0, note: None, version: 3 };
        assert!(session_rules(&task, &Checks::default(), Some(&map), "").ends_with("Carte du projet (version 3, écrite par Manager) :\nsrc/ : le code"));
        let intent = Intent { id: IntentId(1), text: "x".into(), author: Actor::Human, status: IntentStatus::Open, created_at: 0, tasks: Vec::new() };
        assert!(manager_prompt(&intent, None, None, "").ends_with("Pas encore de carte du projet."));
        assert!(manager_prompt(&intent, None, Some(&map), "").contains("Pars de la carte du projet"));
        let checks = Checks { build: None, tests: Some("npm test".into()), format: None };
        assert!(session_rules(&task, &checks, None, "").contains("pas les barrières tests : Zyvro lance lui-même"));
        assert!(allowed_tools(&checks).contains(&"Bash(npm test:*)".to_owned()));
        let kage = Checks { build: None, tests: Some("cargo xtask gate {packages}".into()), format: None };
        assert!(allowed_tools(&kage).contains(&"Bash(cargo xtask gate:*)".to_owned()));
        assert!(session_rules(&task, &kage, None, "").contains("{packages} : -p suivi du nom"));
        assert!(session_prompt(&task).starts_with("Tâche T-7 : Ajouter HELLO.md"));
    }
}
