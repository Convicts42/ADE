//! Moteur d'Atlas Editor : l'état d'un projet, son journal sur disque, et le serveur
//! MCP local par lequel les agents agissent.
//!
//! Sobre en mémoire : un seul thread tokio pour le serveur, l'état courant
//! seulement en mémoire, l'historique sur disque.

pub mod checks;
pub mod ci;
pub mod clis;
pub mod codex_limits;
pub mod engine;
pub mod git;
pub mod job;
pub mod log;
pub mod mcp;
pub mod memory;
pub mod orchestrator;
pub mod steps;
pub mod watchdog;

pub use engine::{Changes, Engine, git_branch};
pub use mcp::{McpAccess, McpServer};
pub use orchestrator::{AgentInfo, AgentKind, AgentsConfig, Orchestrator, StartBlocker};
pub use steps::Step;
