//! Le moteur d'un projet : l'état en mémoire, le journal sur disque, et un
//! signal de changement pour l'interface.
//!
//! Tous les appels passent par [`Engine::call`], qu'ils viennent de
//! l'interface (acteur humain) ou d'un agent (via MCP) : mêmes outils, mêmes
//! règles, même journal.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::watch;
use zyvro_core::event::{Event, EventKind};
use zyvro_core::ids::DecisionId;
use zyvro_core::tools::{self, DecisionWait, PermissionRequest, ToolError};
use zyvro_core::{Actor, ProjectState};

use crate::log::{EventLog, Replay};

/// Dossier du projet où Atlas Editor range son journal.
pub const DATA_DIR: &str = ".zyvro";
const EVENTS_FILE: &str = "events.jsonl";
const WAIT_DEFAULT: Duration = Duration::from_secs(120);
const WAIT_MAX: Duration = Duration::from_secs(600);

const LOCK_FILE: &str = "engine.lock";

pub struct Engine {
    root: PathBuf,
    inner: Mutex<Inner>,
    changes: watch::Sender<u64>,
    replay: Replay,
    /// Tenu ouvert et verrouillé : un seul moteur écrit dans un journal.
    _lock: std::fs::File,
}

struct Inner {
    state: ProjectState,
    log: EventLog,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Décalage de l'heure locale sur UTC, en minutes (60 à Paris en hiver).
pub fn local_offset_minutes() -> i32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        // SAFETY : la structure est entièrement écrite par l'appel.
        let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        let mode = unsafe { GetTimeZoneInformation(&mut tz) };
        // UTC = heure locale + biais ; l'heure d'été ajoute son propre biais.
        let bias = match mode {
            1 => tz.Bias + tz.StandardBias,
            2 => tz.Bias + tz.DaylightBias,
            _ => tz.Bias,
        };
        -bias
    }
    #[cfg(unix)]
    {
        // SAFETY : `localtime_r` écrit toute la structure, qu'on lui donne à zéro.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let now = (now_ms() / 1000) as libc::time_t;
        let ok = unsafe { !libc::localtime_r(&now, &mut tm).is_null() };
        if ok { (tm.tm_gmtoff / 60) as i32 } else { 0 }
    }
    #[cfg(not(any(windows, unix)))]
    {
        0
    }
}

impl Engine {
    /// Ouvre le projet situé à `root` et rejoue son journal. Échoue si un
    /// autre moteur a déjà le projet ouvert.
    pub fn open(root: impl AsRef<Path>) -> io::Result<Arc<Self>> {
        let root = plain_path(std::fs::canonicalize(root.as_ref())?);
        let data = root.join(DATA_DIR);
        std::fs::create_dir_all(&data)?;
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join(LOCK_FILE))?;
        lock.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::ResourceBusy,
                "ce projet est déjà ouvert par une autre instance d’Atlas Editor",
            ),
            std::fs::TryLockError::Error(e) => e,
        })?;
        let (log, state, replay) = EventLog::open(&data.join(EVENTS_FILE))?;
        let (changes, _) = watch::channel(state.seq);
        Ok(Arc::new(Self {
            root,
            inner: Mutex::new(Inner { state, log }),
            changes,
            replay,
            _lock: lock,
        }))
    }

    /// Le fil complet d'une intention qui a quitté la mémoire, relu depuis le
    /// journal (lent sur un gros journal : hors du thread de l'interface).
    pub fn read_archived_intent(&self, id: zyvro_core::ids::IntentId) -> io::Result<Option<ProjectState>> {
        crate::log::EventLog::replay_intent(&self.root().join(DATA_DIR).join(EVENTS_FILE), id)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Nom court du projet : son dossier.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(|| self.root.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub fn replay(&self) -> Replay {
        self.replay
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Un panic pendant un appel ne doit pas bloquer le projet pour toujours.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Lit l'état sans le copier.
    pub fn read<R>(&self, f: impl FnOnce(&ProjectState) -> R) -> R {
        f(&self.lock().state)
    }

    /// Exécute un outil pour `actor`. Les événements produits sont écrits sur
    /// disque avant d'être appliqués : ce qui est visible est déjà enregistré.
    pub fn call(&self, actor: &Actor, tool: &str, input: Value) -> Result<Value, ToolError> {
        let inner = self.lock();
        let now = now_ms();
        let outcome = tools::execute(&inner.state, actor, tool, input, now)?;
        if outcome.events.is_empty() {
            return Ok(outcome.output);
        }
        self.commit(inner, actor, Some(tool), outcome.events, now)
            .map_err(|e| ToolError::Invalid(format!("le journal n’a pas pu être écrit ({e})")))?;
        Ok(outcome.output)
    }

    /// Journalise ce qu'Atlas Editor constate lui-même, hors de tout outil : ce qu'un
    /// agent a consommé, la limite qu'un abonnement a rapportée.
    pub fn record(&self, kinds: Vec<EventKind>) -> io::Result<()> {
        if kinds.is_empty() {
            return Ok(());
        }
        self.commit(self.lock(), &Actor::System, None, kinds, now_ms())
    }

    /// Ajoute les événements au journal, sur disque d'abord, puis les applique.
    fn commit(&self, mut inner: MutexGuard<'_, Inner>, actor: &Actor, tool: Option<&str>, kinds: Vec<EventKind>, now: u64) -> io::Result<()> {
        let first_seq = inner.state.seq + 1;
        let events: Vec<Event> = kinds
            .into_iter()
            .enumerate()
            .map(|(i, kind)| Event { seq: first_seq + i as u64, at: now, actor: actor.clone(), tool: tool.map(str::to_owned), kind })
            .collect();
        for event in &events {
            inner.log.append(event)?;
        }
        inner.log.sync()?;
        for event in &events {
            inner.state.apply(event);
        }
        if inner.state.seq / crate::log::ARCHIVE_EVERY > (first_seq - 1) / crate::log::ARCHIVE_EVERY {
            inner.state.archive(now);
        }
        let seq = inner.state.seq;
        drop(inner);
        self.changes.send_replace(seq);
        Ok(())
    }

    /// `zyvro_decision_wait` : attend qu'une décision ait une réponse.
    pub async fn wait_decision(&self, actor: &Actor, input: Value) -> Result<Value, ToolError> {
        let wait: DecisionWait =
            serde_json::from_value(input.clone()).map_err(|e| ToolError::BadArguments(e.to_string()))?;
        let id: DecisionId = wait.decision.parse().map_err(ToolError::BadArguments)?;
        let timeout = wait.timeout_seconds.map_or(WAIT_DEFAULT, |s| Duration::from_secs(s.into()).min(WAIT_MAX));
        let deadline = tokio::time::Instant::now() + timeout;
        let mut changes = self.changes.subscribe();
        loop {
            let answered = self.read(|s| s.decisions.get(&id).map(|d| !d.is_open()));
            match answered {
                None => return Err(ToolError::NotFound(id.to_string())),
                Some(true) => return self.call(actor, tools::DECISION_GET, input),
                Some(false) => {}
            }
            match tokio::time::timeout_at(deadline, changes.changed()).await {
                Ok(Ok(())) => continue,
                Ok(Err(_)) | Err(_) => {
                    return Ok(json!({
                        "decision": id,
                        "status": "open",
                        "timed_out": true,
                        "next": "Toujours sans réponse : continue ce qui ne dépend pas de cette décision, puis rappelle zyvro_decision_wait.",
                    }));
                }
            }
        }
    }

    /// Réveille les abonnés sans changer l'état (agents lancés ou arrêtés…).
    pub fn poke(&self) {
        self.changes.send_modify(|_| {});
    }

    /// Attend qu'une décision ait une réponse ; `None` à l'échéance.
    async fn wait_resolution(&self, id: DecisionId, deadline: Option<tokio::time::Instant>) -> Result<Option<(String, Option<String>)>, ToolError> {
        let mut changes = self.changes.subscribe();
        loop {
            let state = self.read(|s| {
                s.decisions.get(&id).map(|d| d.resolution.as_ref().map(|r| (r.answer.clone(), r.note.clone())))
            });
            match state {
                None => return Err(ToolError::NotFound(id.to_string())),
                Some(Some(answer)) => return Ok(Some(answer)),
                Some(None) => {}
            }
            let changed = match deadline {
                Some(deadline) => match tokio::time::timeout_at(deadline, changes.changed()).await {
                    Ok(result) => result.is_ok(),
                    Err(_) => return Ok(None),
                },
                None => changes.changed().await.is_ok(),
            };
            if !changed {
                return Ok(None);
            }
        }
    }

    /// `zyvro_permission_request` : une session Claude Code demande une
    /// permission. La demande devient une décision ; on attend l'humain, sans
    /// limite de temps. Si l'agent abandonne (annulation, connexion fermée),
    /// la demande est close pour ne pas traîner dans Needs you.
    pub async fn permission_request(
        &self,
        actor: &Actor,
        input: Value,
        cancelled: impl std::future::Future<Output = ()>,
    ) -> Result<Value, ToolError> {
        let Actor::Agent(agent) = actor else {
            return Err(ToolError::Forbidden("réservé aux sessions lancées par Atlas Editor".into()));
        };
        let request: PermissionRequest =
            serde_json::from_value(input).map_err(|e| ToolError::BadArguments(e.to_string()))?;
        if self.read(|s| granted_for_session(s, actor, &request.tool_name)) {
            return Ok(request.reply("session", None));
        }
        // Sessions autonomes : tout ce qui reste dans leur emplacement de travail
        // leur est accordé ; l'humain ne voit que les actions à risque, et pourquoi.
        let risk = self.session_risk(&request);
        if self.read(|s| s.policy.autonomous) {
            let Some(why) = risk else { return Ok(request.reply("once", None)) };
            // Le reste aussi, sans te le poser : refusé s'il n'a rien à faire
            // dans une session, accordé sinon ; une trace dans « Maintenant ».
            let full = request.input.get("command").or_else(|| request.input.get("file_path")).and_then(Value::as_str).unwrap_or(&request.tool_name);
            let line = full.lines().next().unwrap_or("").trim();
            let what = if line.chars().count() > 120 || full.lines().count() > 1 { format!("{}…", line.chars().take(120).collect::<String>()) } else { line.to_owned() };
            let refused = zyvro_core::policy::refused_without_asking(why);
            let verdict = if refused { "refusé" } else { "accordé" };
            let _ = self.record(vec![EventKind::Notice { text: format!("{agent} : {verdict} « {what} » ({why}).") }]);
            return Ok(if refused {
                let message = format!(
                    "Atlas Editor refuse sans demander : cette action {why}. Pousser, ouvrir une PR, lancer la CI, c'est Atlas Editor qui le fait après la fusion ; arrêter des programmes ou toucher au système n'est jamais le travail d'une session. Fais autrement, ou dis-le dans ton compte rendu."
                );
                json!({ "behavior": "deny", "message": message })
            } else {
                request.reply("once", None)
            });
        }
        // Claude Code ne pose qu'une demande à la fois : une nouvelle demande
        // remplace celles qu'il a abandonnées (elles ne doivent pas traîner).
        let stale: Vec<DecisionId> = self.read(|s| {
            s.open_decisions()
                .filter(|d| d.requested_by == *actor && d.kind.is_permission())
                .map(|d| d.id)
                .collect()
        });
        for id in stale {
            self.expire(id, "Remplacée par une demande plus récente de la session.");
        }
        let task = self.read(|s| {
            s.tasks
                .values()
                .find(|t| t.agent.as_deref() == Some(agent.as_str()) && t.stage < zyvro_core::work::Stage::Merged)
                .map(|t| t.id)
        });
        let mut ask = request.ask(task);
        if let (Some(why), Some(facts)) = (risk, ask["facts"].as_array_mut()) {
            facts.push(json!({ "label": "Pourquoi Atlas Editor te demande", "text": format!("cette action {why}") }));
        }
        let asked = self.call(actor, tools::ASK_HUMAN, ask)?;
        let id: DecisionId = asked["decision"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| ToolError::Invalid("décision non créée".into()))?;

        let mut guard = CloseOnDrop { engine: self, decision: Some(id) };
        let answer = tokio::select! {
            answer = self.wait_resolution(id, None) => answer?,
            () = cancelled => None,
        };
        match answer {
            Some((answer, note)) => {
                guard.decision = None;
                Ok(request.reply(&answer, note.as_deref()))
            }
            // La garde clôt la demande en sortant.
            None => Ok(request.reply("deny", Some("la demande a été abandonnée"))),
        }
    }

    /// Ce qui rend la demande risquée : ce qui sort des emplacements de travail
    /// des sessions (et du dossier temporaire), publie, installe ou arrête.
    fn session_risk(&self, request: &PermissionRequest) -> Option<&'static str> {
        let inside: Vec<String> = [self.root().join(DATA_DIR).join("worktrees"), std::env::temp_dir()]
            .iter()
            .map(|p| zyvro_core::policy::normalize_host_path(&p.to_string_lossy()))
            .collect();
        zyvro_core::policy::permission_risk(&request.tool_name, &request.input, &inside)
    }

    /// Clôt les demandes encore ouvertes d'une session qui s'arrête.
    pub fn close_requests_of(&self, agent: &str) {
        let open: Vec<DecisionId> = self.read(|s| {
            s.open_decisions()
                .filter(|d| d.requested_by == Actor::Agent(agent.to_owned()) && d.kind.is_permission())
                .map(|d| d.id)
                .collect()
        });
        for id in open {
            self.expire(id, "La session s’est arrêtée.");
        }
    }

    /// Clôt une demande restée sans réponse (refus d'Atlas Editor, avec la raison).
    pub fn expire(&self, id: DecisionId, why: &str) {
        let open = self.read(|s| s.decisions.get(&id).is_some_and(|d| d.is_open()));
        if open {
            // « expired » vaut pour toute décision ; pour une permission, c'est un refus.
            let _ = self.call(&Actor::System, tools::DECISION_RESOLVE, json!({ "decision": id, "answer": tools::EXPIRED, "note": why }));
        }
    }

    /// Un abonnement aux changements d'état.
    pub fn changes(&self) -> Changes {
        Changes(self.changes.subscribe())
    }
}

/// L'humain a déjà répondu « pour la session » à une demande de cet agent
/// pour cet outil : les suivantes passent sans lui être reposées.
fn granted_for_session(state: &ProjectState, agent: &Actor, tool: &str) -> bool {
    state.decisions.values().any(|d| {
        d.requested_by == *agent
            && d.resolution.as_ref().is_some_and(|r| r.answer == "session")
            && d.facts.iter().any(|f| f.label == "Outil" && f.text == tool)
    })
}

/// Clôt la demande si l'attente s'arrête sans réponse (future abandonnée).
struct CloseOnDrop<'a> {
    engine: &'a Engine,
    decision: Option<DecisionId>,
}

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.decision.take() {
            self.engine.expire(id, "La session a abandonné cette demande.");
        }
    }
}

/// Signal de changement, utilisable depuis n'importe quel exécuteur.
pub struct Changes(watch::Receiver<u64>);

impl Changes {
    /// Attend le prochain changement ; `None` si le moteur s'est arrêté.
    pub async fn next(&mut self) -> Option<u64> {
        self.0.changed().await.ok()?;
        Some(*self.0.borrow_and_update())
    }
}

/// Retire le préfixe `\\?\` que Windows ajoute aux chemins canoniques, quand
/// le chemin reste valide sans lui (affichage, passage à d'autres outils).
fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC\\") && rest.len() < 260 => PathBuf::from(rest),
        _ => path,
    }
}

/// La branche Git courante, lue directement dans `.git` (sans lancer git).
pub fn git_branch(root: &Path) -> Option<String> {
    let dot_git = root.join(".git");
    let git_dir = if dot_git.is_file() {
        // Worktree : « gitdir: <chemin> ».
        let content = std::fs::read_to_string(&dot_git).ok()?;
        PathBuf::from(content.trim().strip_prefix("gitdir:")?.trim())
    } else {
        dot_git
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => Some(branch.to_owned()),
        None => Some(head.chars().take(7).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zyvro-test-{name}-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_archived_intention_is_read_back_from_the_journal() {
        use zyvro_core::ids::{IntentId, TaskId};
        let dir = temp_project("relire");
        let engine = Engine::open(&dir).unwrap();
        let plan = |intent: &str, title: &str| json!({ "intent": intent, "tasks": [{ "key": "a", "title": title, "brief": "", "role": "implementer", "budget": 100000 }] });
        engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Streaming de textures" })).unwrap();
        engine.call(&Actor::Manager, tools::PLAN_COMMIT, plan("I-1", "File d’E/S")).unwrap();
        engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Autre chose" })).unwrap();
        engine.call(&Actor::Manager, tools::PLAN_COMMIT, plan("I-2", "Autre tâche")).unwrap();
        engine.call(&Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" })).unwrap();
        engine.call(&Actor::Agent("t-1".into()), tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "activity": "12 tests" })).unwrap();
        engine.call(&Actor::System, tools::ASK_HUMAN, json!({ "kind": "review", "title": "T-1", "task": "T-1", "actions": [{ "id": "approve/T-1", "label": "Oui" }] })).unwrap();
        engine.call(&Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "approve/T-1" })).unwrap();
        let path = dir.join(DATA_DIR).join("events.jsonl");
        let s = crate::log::EventLog::replay_intent(&path, IntentId(1)).unwrap().expect("dans le journal");
        assert_eq!(s.intents.keys().copied().collect::<Vec<_>>(), vec![IntentId(1)], "elle seule");
        assert_eq!(s.tasks.keys().copied().collect::<Vec<_>>(), vec![TaskId(1)]);
        assert_eq!(s.tasks[&TaskId(1)].summary.as_deref(), Some("12 tests"));
        assert!(s.decisions.values().any(|d| d.task == Some(TaskId(1)) && !d.is_open()), "sa décision, tranchée");
        assert!(!s.decisions.values().any(|d| d.kind == zyvro_core::decision::DecisionKind::Plan && d.intent == Some(IntentId(2))));
        assert!(crate::log::EventLog::replay_intent(&path, IntentId(9)).unwrap().is_none());
        drop(engine);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn state_survives_a_restart() {
        let dir = temp_project("restart");
        {
            let engine = Engine::open(&dir).unwrap();
            engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Streaming de textures" })).unwrap();
            engine
                .call(
                    &Actor::Manager,
                    tools::ASK_HUMAN,
                    json!({ "kind": "question", "title": "Quel filtre ?", "choices": [
                        { "key": "1", "label": "Kaiser" }, { "key": "2", "label": "Box" }
                    ]}),
                )
                .unwrap();
            engine.call(&Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "2" })).unwrap();
        }
        let engine = Engine::open(&dir).unwrap();
        assert_eq!(engine.replay(), Replay { events: 4, skipped: 0 });
        engine.read(|s| {
            assert_eq!(s.intents.len(), 1);
            assert_eq!(s.waiting_count(), 0);
            assert_eq!(s.knowledge.len(), 1);
            assert_eq!(s.next_decision_id(), DecisionId(2));
        });
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_torn_last_line_is_skipped_and_does_not_corrupt_the_next_event() {
        let dir = temp_project("torn");
        {
            let engine = Engine::open(&dir).unwrap();
            engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "un" })).unwrap();
        }
        let file = dir.join(DATA_DIR).join(EVENTS_FILE);
        let mut content = std::fs::read_to_string(&file).unwrap();
        content.push_str("{\"seq\":2,\"at\":");
        std::fs::write(&file, content).unwrap();
        {
            let engine = Engine::open(&dir).unwrap();
            assert_eq!(engine.replay().skipped, 1);
            engine.call(&Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "deux" })).unwrap();
        }
        let engine = Engine::open(&dir).unwrap();
        assert_eq!(engine.replay(), Replay { events: 2, skipped: 1 });
        engine.read(|s| assert_eq!(s.intents.len(), 2));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_project_has_a_single_engine() {
        let dir = temp_project("lock");
        let first = Engine::open(&dir).unwrap();
        let second = Engine::open(&dir).err().expect("le second moteur doit être refusé");
        assert_eq!(second.kind(), io::ErrorKind::ResourceBusy);
        drop(first);
        assert!(Engine::open(&dir).is_ok(), "le verrou est rendu à la fermeture");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn permission_requests_wait_for_the_human_and_remember_the_session() {
        let dir = temp_project("perm");
        let engine = Engine::open(&dir).unwrap();
        // Sessions tenues en laisse : tout passe par l'humain.
        engine.call(&Actor::Human, tools::POLICY_SET, json!({ "autonomous": false })).unwrap();
        let agent = Actor::Agent("t-1".into());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let bash = json!({ "tool_name": "Bash", "input": { "command": "cargo build" } });

        // L'humain répond « pour la session » pendant que la session attend.
        let reply = rt.block_on(async {
            let ask = engine.permission_request(&agent, bash.clone(), std::future::pending());
            let answer = async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                engine.call(&Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "session" })).unwrap();
            };
            tokio::join!(ask, answer).0.unwrap()
        });
        assert_eq!(reply["behavior"], json!("allow"));
        assert_eq!(reply["updatedInput"]["command"], json!("cargo build"));

        // La demande suivante pour le même outil passe sans décision.
        let again = rt.block_on(engine.permission_request(&agent, bash.clone(), std::future::pending())).unwrap();
        assert_eq!(again["behavior"], json!("allow"));
        engine.read(|s| assert_eq!(s.decisions.len(), 1));

        // Une vieille demande restée ouverte (abandonnée côté Claude Code)…
        engine.call(&agent, tools::ASK_HUMAN, json!({ "kind": "perm_shell", "title": "ancienne demande" })).unwrap();

        // … est remplacée par la suivante. Un autre outil repasse par l'humain ;
        // si l'agent abandonne, la demande est close.
        let web = json!({ "tool_name": "WebFetch", "input": { "url": "https://example.com" } });
        let abandoned = rt
            .block_on(engine.permission_request(&agent, web, async {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }))
            .unwrap();
        assert_eq!(abandoned["behavior"], json!("deny"));
        engine.read(|s| {
            assert_eq!(s.waiting_count(), 0);
            let closed_by_zyvro = |id| s.decisions[&DecisionId(id)].resolution.as_ref().map(|r| (r.by.clone(), r.note.clone()));
            assert_eq!(closed_by_zyvro(2), Some((Actor::System, Some("Remplacée par une demande plus récente de la session.".into()))));
            assert_eq!(closed_by_zyvro(3), Some((Actor::System, Some("La session a abandonné cette demande.".into()))));
        });
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn autonomous_sessions_only_ask_what_is_risky() {
        let dir = temp_project("autonomous");
        let engine = Engine::open(&dir).unwrap();
        let agent = Actor::Agent("t-1".into());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let python = json!({ "tool_name": "Bash", "input": { "command": "cd crates/kage_vfs && python - <<'EOF'
open('a','w')
EOF" } });
        let reply = rt.block_on(engine.permission_request(&agent, python, std::future::pending())).unwrap();
        assert_eq!(reply["behavior"], json!("allow"));
        engine.read(|s| assert!(s.decisions.is_empty(), "rien n'est demandé à l'humain"));

        // Le risqué aussi, sans rien demander : publier est refusé (c'est
        // l'affaire d'Atlas Editor), installer est accordé ; une trace pour chacun.
        let push = json!({ "tool_name": "Bash", "input": { "command": "git push origin main" } });
        let reply = rt.block_on(engine.permission_request(&agent, push, std::future::pending())).unwrap();
        assert_eq!(reply["behavior"], json!("deny"));
        assert!(reply["message"].as_str().unwrap().contains("Atlas Editor refuse sans demander"));
        let kill = json!({ "tool_name": "PowerShell", "input": { "command": "Stop-Process -Name zyvro" } });
        assert_eq!(rt.block_on(engine.permission_request(&agent, kill, std::future::pending())).unwrap()["behavior"], json!("deny"));
        let install = json!({ "tool_name": "Bash", "input": { "command": "pip install ruff" } });
        assert_eq!(rt.block_on(engine.permission_request(&agent, install, std::future::pending())).unwrap()["behavior"], json!("allow"));
        engine.read(|s| {
            assert!(s.decisions.is_empty(), "jamais posé à l'humain");
            let notes: Vec<&str> = s.notices.iter().map(|n| n.text.as_str()).collect();
            assert!(notes.iter().any(|n| n.starts_with("t-1 : refusé « git push origin main » (publie")), "{notes:?}");
            assert!(notes.iter().any(|n| n.starts_with("t-1 : accordé « pip install ruff »")), "{notes:?}");
        });
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejected_calls_write_nothing() {
        let dir = temp_project("rejected");
        let engine = Engine::open(&dir).unwrap();
        assert!(engine.call(&Actor::Human, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [] })).is_err());
        let size = std::fs::metadata(dir.join(DATA_DIR).join(EVENTS_FILE)).unwrap().len();
        assert_eq!(size, 0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn waiting_returns_once_the_human_answers() {
        let dir = temp_project("wait");
        let engine = Engine::open(&dir).unwrap();
        engine.call(&Actor::Agent("a".into()), tools::ASK_HUMAN, json!({ "kind": "perm_shell", "title": "cargo build" })).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let waiter = engine.clone();
        let agent = Actor::Agent("a".into());
        let answer = rt.block_on(async move {
            let wait = waiter.wait_decision(&agent, json!({ "decision": "D-1", "timeout_seconds": 5 }));
            let answer = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                engine.call(&Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "once" })).unwrap();
            };
            let (result, ()) = tokio::join!(wait, answer);
            result.unwrap()
        });
        assert_eq!(answer["status"], json!("resolved"));
        assert_eq!(answer["answer"]["answer"], json!("once"));
        std::fs::remove_dir_all(dir).ok();
    }
}
