//! Rejoue, sans agent, la fin d'une intention sur un dépôt jetable qui a un
//! amont : une tâche fusionnée, puis Atlas Editor pousse seul vers origin/main et dit
//! dans le fil ce qui est parti, avant le bilan du manager.
//! `cargo run -p zyvro-engine --example publish_live -- <dossier vide>`

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;
use zyvro_core::Actor;
use zyvro_core::event::EventKind;
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::tools;
use zyvro_engine::{AgentsConfig, Engine, McpServer, Orchestrator, git};

fn run(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().expect("git");
    assert!(out.status.success(), "git {args:?} : {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("dossier"));
    let _ = std::fs::remove_dir_all(&root);
    let remote = root.with_extension("remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    std::fs::create_dir_all(&root).unwrap();
    run(&root, &["init", "-q", "-b", "main"]);
    for (k, v) in [("user.name", "essai"), ("user.email", "essai@localhost"), ("core.autocrlf", "false")] {
        run(&root, &["config", k, v]);
    }
    std::fs::write(root.join("README.md"), "# Essai\n").unwrap();
    run(&root, &["add", "."]);
    run(&root, &["commit", "-q", "-m", "Premier commit"]);
    run(&root, &["init", "-q", "--bare", "-b", "main", &remote.display().to_string()]);
    run(&root, &["remote", "add", "origin", &remote.display().to_string()]);
    run(&root, &["push", "-q", "-u", "origin", "main"]);

    let engine = Engine::open(&root).unwrap();
    let call = |actor: Actor, tool: &str, input: serde_json::Value| engine.call(&actor, tool, input).unwrap_or_else(|e| panic!("{tool} : {e}"));
    call(Actor::Human, tools::INTENT_SUBMIT, json!({ "text": "Ajoute un fichier HELLO" }));
    engine.record(vec![EventKind::IntentRead { intent: IntentId(1), upto: 1 }]).unwrap();
    call(Actor::Manager, tools::PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "Ajouter HELLO.md", "brief": "…", "role": "implementer", "budget": 200000 }] }));
    call(Actor::Human, tools::PLAN_LAUNCH, json!({ "intent": "I-1" }));
    // La session a commité sur sa branche ; Atlas Editor a fusionné.
    run(&root, &["checkout", "-q", "-b", "zyvro/T-1"]);
    std::fs::write(root.join("HELLO.md"), "Bonjour\n").unwrap();
    run(&root, &["add", "."]);
    run(&root, &["commit", "-q", "-m", "Ajoute HELLO.md (T-1)"]);
    run(&root, &["checkout", "-q", "main"]);
    call(Actor::Agent("t-1".into()), tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "activity": "HELLO.md ajouté." }));
    println!("fusion : {:?}", git::merge_task(&root, TaskId(1), "Ajouter HELLO.md"));
    call(Actor::System, tools::TASK_UPDATE, json!({ "task": "T-1", "stage": "merged", "activity": "Fusionnée" }));

    let server = McpServer::start(engine.clone()).unwrap();
    let config = AgentsConfig { enabled: false, ..AgentsConfig::default() };
    let _orchestrator = Orchestrator::start(engine.clone(), &server, config);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) && engine.read(|s| s.publications.is_empty()) {
        std::thread::sleep(Duration::from_millis(250));
    }
    let publication = engine.read(|s| s.publications.get(&IntentId(1)).cloned()).expect("rien n'a été poussé");
    println!("poussé en {:.1} s : {}", started.elapsed().as_secs_f32(), publication.summary());
    let integration = run(&root, &["rev-parse", "zyvro/integration"]);
    let pushed = run(&remote, &["rev-parse", "refs/heads/main"]);
    assert_eq!(pushed, integration, "l'amont a la branche d’Atlas Editor");
    assert_eq!(publication.commit, pushed);
    for m in engine.read(|s| s.intents[&IntentId(1)].messages.clone()) {
        println!("[{:?}] {}", m.from, m.text);
    }
    println!("ok : origin/main = {}", &pushed[..7]);
}
