//! Sert un projet Zyvro sans interface : le serveur MCP seul.
//!
//! Utile pour brancher un agent à la main ou tester les outils :
//! `cargo run -p zyvro-engine --bin zyvro-serve -- <dossier du projet>`.
//! Affiche l'URL et un jeton par rôle, puis tourne jusqu'à Ctrl+C.

use zyvro_core::Actor;
use zyvro_engine::{Engine, McpServer};

fn main() -> std::io::Result<()> {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let engine = Engine::open(&root)?;
    let server = McpServer::start(engine.clone())?;
    let replay = engine.replay();

    println!("projet   {}", engine.root().display());
    println!("journal  {} événements rejoués, {} lignes ignorées", replay.events, replay.skipped);
    println!("url      {}", server.url());
    println!("manager  {}", server.grant(Actor::Manager));
    println!("agent    {}", server.grant(Actor::Agent("essai".into())));
    println!("humain   {}", server.grant(Actor::Human));
    println!("(Ctrl+C pour arrêter)");

    // Le serveur tourne dans son thread ; celui-ci attend la fin du processus.
    loop {
        std::thread::park();
    }
}
