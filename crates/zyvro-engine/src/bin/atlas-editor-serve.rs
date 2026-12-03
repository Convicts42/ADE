//! Sert un projet Atlas Editor sans interface : le serveur MCP seul.
//!
//! Utile pour brancher un agent à la main ou tester les outils :
//! `cargo run -p zyvro-engine --bin atlas-editor-serve -- <dossier du projet> [--agents]`.
//! Affiche l'URL et un jeton par rôle, puis tourne jusqu'à Ctrl+C. Avec
//! `--agents`, l'orchestrateur tourne aussi : manager, sessions, relectures.

use zyvro_core::Actor;
use zyvro_engine::{AgentsConfig, Engine, McpServer, Orchestrator};

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let agents = args.iter().any(|a| a == "--agents");
    let root = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| ".".into());
    let engine = Engine::open(&root)?;
    let server = McpServer::start(engine.clone())?;
    let replay = engine.replay();

    println!("projet   {}", engine.root().display());
    println!("journal  {} événements rejoués, {} lignes ignorées", replay.events, replay.skipped);
    println!("url      {}", server.url());
    println!("manager  {}", server.grant(Actor::Manager));
    println!("agent    {}", server.grant(Actor::Agent("essai".into())));
    println!("humain   {}", server.grant(Actor::Human));
    let _orchestrator = agents.then(|| {
        let orchestrator = Orchestrator::start(engine.clone(), &server, AgentsConfig::default());
        println!("agents   {} session(s) au plus", orchestrator.max_sessions());
        orchestrator
    });
    println!("(Ctrl+C pour arrêter)");

    // Le serveur tourne dans son thread ; celui-ci attend la fin du processus.
    loop {
        std::thread::park();
    }
}
