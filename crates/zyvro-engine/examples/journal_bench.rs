//! Mesure l'ouverture d'un projet au long cours : temps de rejeu et mémoire.
//!
//! ```text
//! cargo run --release -p zyvro-engine --example journal_bench -- <dossier> [tâches]
//! ```
//!
//! Si le dossier n'a pas encore de journal, le banc en fabrique un : des
//! intentions découpées en trois tâches qui passent chacune par tout le
//! parcours (session, permission, vérifications, relecture, revue, fusion),
//! étalées dans le temps, avec du savoir enregistré au fil de l'eau. Puis il
//! ouvre le projet comme Atlas Editor et dit ce que ça coûte.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};
use zyvro_core::checks::{CheckResult, CheckRun, CheckStatus};
use zyvro_core::cost::{Provider, Run, RunOutcome, RunRole, Tokens, UsageLimit};
use zyvro_core::event::{Event, EventKind};
use zyvro_core::tools;
use zyvro_core::work::GateKind;
use zyvro_core::{Actor, ProjectState};
use zyvro_engine::Engine;

struct Writer {
    state: ProjectState,
    out: BufWriter<File>,
    at: u64,
}

impl Writer {
    fn push(&mut self, actor: &Actor, tool: Option<&str>, kind: EventKind) {
        let event = Event { seq: self.state.seq + 1, at: self.at, actor: actor.clone(), tool: tool.map(str::to_owned), kind };
        serde_json::to_writer(&mut self.out, &event).unwrap();
        self.out.write_all(b"\n").unwrap();
        self.state.apply(&event);
    }

    fn call(&mut self, actor: Actor, tool: &str, input: Value) -> Value {
        self.at += 45_000;
        let outcome = tools::execute(&self.state, &actor, tool, input, self.at).unwrap_or_else(|e| panic!("{tool} : {e}"));
        for kind in outcome.events {
            self.push(&actor, Some(tool), kind);
        }
        outcome.output
    }

    fn record(&mut self, kind: EventKind) {
        self.at += 45_000;
        self.push(&Actor::System, None, kind);
    }
}

/// Des mots propres à `seed` : le savoir refuse ce qui ressemble trop à une entrée existante.
fn unique(words: usize, seed: usize) -> String {
    (0..words).map(|k| format!("m{}x{k}", seed * 131 + k * 17)).collect::<Vec<_>>().join(" ")
}

fn text(words: usize, seed: usize) -> String {
    const WORDS: [&str; 12] = ["module", "chargement", "rendu", "cache", "texture", "file", "asynchrone", "vérifier", "erreur", "tests", "interface", "journal"];
    (0..words).map(|i| WORDS[(i * 7 + seed) % WORDS.len()]).collect::<Vec<_>>().join(" ")
}

fn generate(dir: &Path, tasks: u32) {
    let data = dir.join(".zyvro");
    std::fs::create_dir_all(&data).unwrap();
    let out = BufWriter::new(File::create(data.join("events.jsonl")).unwrap());
    // Deux ans plus tôt, pour que le travail s'étale dans le temps.
    let start = zyvro_engine::engine::now_ms().saturating_sub(2 * 365 * 86_400_000);
    let mut w = Writer { state: ProjectState::default(), out, at: start };
    w.call(Actor::Human, tools::CHECKS_SET, json!({ "build": "cargo build", "tests": "cargo test" }));
    let intents = tasks.div_ceil(3);
    for i in 0..intents as usize {
        let intent = w.call(Actor::Human, tools::INTENT_SUBMIT, json!({ "text": text(14, i) }))["intent"].as_str().unwrap().to_owned();
        let planned: Vec<Value> = (0..3)
            .map(|k| {
                json!({
                    "key": format!("k{k}"),
                    "title": text(6, i + k),
                    "brief": text(70, i * 3 + k),
                    "role": "implementer",
                    "budget": 300000,
                    "depends_on": if k == 2 { vec!["k0"] } else { vec![] }
                })
            })
            .collect();
        let plan = w.call(Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": intent, "tasks": planned }));
        let ids: Vec<String> = plan["tasks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_owned()).collect();
        for (k, task) in ids.iter().enumerate() {
            let agent = format!("t-{}", task.trim_start_matches("T-"));
            let session = Actor::Agent(agent.clone());
            w.call(Actor::System, tools::TASK_UPDATE, json!({ "task": task, "stage": "running", "agent": agent, "activity": "Session lancée" }));
            for step in 0..4 {
                w.call(session.clone(), tools::TASK_UPDATE, json!({ "task": task, "activity": text(18, step + k) }));
            }
            w.call(Actor::System, tools::TASK_UPDATE, json!({ "task": task, "spent_add": 60000 }));
            // Une permission demandée puis accordée.
            let asked = w.call(Actor::System, tools::ASK_HUMAN, json!({
                "kind": "perm_shell", "title": "Lancer « cargo test »", "task": task,
                "facts": [{ "label": "Outil", "text": "Bash" }, { "label": "Pourquoi", "text": text(20, k) }]
            }));
            let d = asked["decision"].as_str().unwrap().to_owned();
            w.call(Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": d, "answer": "once" }));
            w.call(session.clone(), tools::TASK_UPDATE, json!({ "task": task, "stage": "review", "activity": text(25, k) }));
            w.record(EventKind::RunRecorded {
                run: Run {
                    provider: Provider::Claude,
                    role: RunRole::Session,
                    agent: agent.clone(),
                    task: Some(task.clone()),
                    intent: Some(intent.clone()),
                    model: Some("claude-sonnet-5-5".into()),
                    effort: None,
                    started_at: w.at - 600_000,
                    ended_at: w.at,
                    tokens: Tokens { input: 40, output: 3_000, cache_read: 400_000, cache_write: 25_000 },
                    cost_cents: Some(25),
                    turns: Some(14),
                    outcome: RunOutcome::Done,
                },
            });
            let run = CheckRun {
                commit: format!("{:040x}", i * 3 + k),
                dirty: false,
                results: vec![
                    CheckResult { gate: GateKind::Build, command: "cargo build".into(), status: CheckStatus::Passed, duration_ms: 9_000, output: String::new() },
                    CheckResult { gate: GateKind::Tests, command: "cargo test".into(), status: CheckStatus::Passed, duration_ms: 31_000, output: String::new() },
                ],
                at: w.at,
            };
            w.record(EventKind::ChecksRan { task: task.parse().unwrap(), run });
            w.call(Actor::System, tools::TASK_UPDATE, json!({ "task": task, "gates": [{ "gate": "build", "state": "passed" }, { "gate": "tests", "state": "passed" }, { "gate": "review", "state": "running" }] }));
            w.call(Actor::Agent(format!("relecture-{agent}")), tools::REVIEW_SUBMIT, json!({ "task": task, "verdict": "approve", "summary": text(30, k) }));
            let review = w.call(Actor::System, tools::ASK_HUMAN, json!({
                "kind": "review", "title": format!("{task} est prête à relire"), "task": task, "body": text(25, k),
                "facts": [{ "label": "Changements", "text": "3 fichiers, +120 −14" }, { "label": "Relecture", "text": text(30, k) }],
                "actions": [{ "id": format!("approve/{task}"), "label": "Approuver" }, { "id": format!("changes/{task}"), "label": "Changer" }]
            }));
            let d = review["decision"].as_str().unwrap().to_owned();
            w.call(Actor::Human, tools::DECISION_RESOLVE, json!({ "decision": d, "answer": format!("approve/{task}") }));
            w.call(Actor::System, tools::TASK_UPDATE, json!({ "task": task, "stage": "approved", "gates": [{ "gate": "approval", "state": "passed" }] }));
            w.call(Actor::System, tools::TASK_UPDATE, json!({ "task": task, "stage": "merged", "gates": [{ "gate": "merge", "state": "passed" }], "activity": "Fusionnée" }));
        }
        w.call(Actor::Human, tools::INTENT_UPDATE, json!({ "intent": intent, "status": "done" }));
        if i % 3 == 0 {
            w.call(Actor::Agent("t-1".into()), tools::KNOWLEDGE_RECORD, json!({ "kind": "convention", "title": unique(8, i), "body": format!("{} {}", unique(12, i + 7_919), text(28, i)), "tags": [format!("m{i}")] }));
        }
        if i % 40 == 0 {
            let limit = UsageLimit { provider: Provider::Claude, window: "seven_day".into(), percent: (i % 100) as u8, resets_at: Some(w.at + 86_400_000), status: "allowed".into(), observed_at: w.at };
            w.record(EventKind::UsageObserved { limit });
        }
        // Une vingtaine de tâches par jour.
        w.at += 86_400_000 / 7;
    }
    w.out.flush().unwrap();
}

/// Mémoire du processus : (de travail, privée), en Mo.
fn memory() -> (f64, f64) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY : la structure est remplie par l'appel, sa taille est donnée.
        let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) };
        (c.WorkingSetSize as f64 / 1e6, c.PrivateUsage as f64 / 1e6)
    }
    #[cfg(not(windows))]
    {
        (0.0, 0.0)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("dossier du projet"));
    let tasks: u32 = args.next().and_then(|t| t.parse().ok()).unwrap_or(15_000);
    let journal = dir.join(".zyvro").join("events.jsonl");
    if !journal.exists() {
        let t = Instant::now();
        generate(&dir, tasks);
        println!("journal fabriqué : {tasks} tâches en {:.1} s", t.elapsed().as_secs_f64());
    }
    let size = std::fs::metadata(&journal).map_or(0, |m| m.len());
    let before = memory();
    let t = Instant::now();
    let engine = Engine::open(&dir).expect("ouverture");
    let opened = t.elapsed();
    let after = memory();
    let (tasks, decisions, knowledge) = engine.read(|s| (s.tasks.len(), s.decisions.len(), s.knowledge.len()));
    println!(
        "journal {:.1} Mo, {} événements · ouverture {:.2} s · en mémoire : {tasks} tâches, {decisions} décisions, {knowledge} savoirs",
        size as f64 / 1e6,
        engine.replay().events,
        opened.as_secs_f64()
    );
    println!(
        "mémoire du processus : {:.0} → {:.0} Mo de travail, {:.0} → {:.0} Mo privés",
        before.0, after.0, before.1, after.1
    );
    // Une décision ouverte se cherche à chaque image : combien ça coûte.
    let t = Instant::now();
    for _ in 0..100 {
        engine.read(|s| s.waiting_count());
    }
    println!("compter les décisions ouvertes : {:.2} ms", t.elapsed().as_secs_f64() * 10.0);
}
