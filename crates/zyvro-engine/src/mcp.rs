//! Serveur MCP local : les outils du cœur, exposés aux agents.
//!
//! Il n'écoute que sur 127.0.0.1, sur un port choisi par le système, dans un
//! seul thread (runtime tokio mono-thread) pour rester léger. Chaque agent
//! reçoit un jeton (en-tête `Authorization: Bearer …`) qui dit qui il est :
//! le manager, ou une session nommée. Sans jeton connu, aucun outil ne s'exécute.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::sync::{Arc, Mutex};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use zyvro_core::Actor;
use zyvro_core::tools;

use crate::engine::Engine;

const INSTRUCTIONS: &str = "Atlas Editor est l’atelier où tu travailles : un humain dirige, des agents écrivent le code. \
Rends compte de ton avancement avec zyvro_task_update. Cherche dans le savoir du projet (zyvro_knowledge_search) avant de redécouvrir quelque chose, \
et enregistre ce qui servira aux suivants (zyvro_knowledge_record). Ne sollicite l’humain (zyvro_ask_human) que pour une décision qui lui revient vraiment.";

type Tokens = Arc<Mutex<HashMap<String, Actor>>>;

pub struct McpServer {
    access: McpAccess,
    cancel: CancellationToken,
    runtime: tokio::runtime::Handle,
}

/// De quoi brancher un agent : l'adresse du serveur et la délivrance des jetons.
#[derive(Clone)]
pub struct McpAccess {
    url: String,
    tokens: Tokens,
}

impl McpAccess {
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Crée un jeton pour `actor`. À passer à l'agent dans sa configuration MCP.
    pub fn grant(&self, actor: Actor) -> String {
        let token = random_token();
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).insert(token.clone(), actor);
        token
    }

    pub fn revoke(&self, token: &str) {
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).remove(token);
    }
}

impl McpServer {
    /// Démarre le serveur dans son propre thread.
    pub fn start(engine: Arc<Engine>) -> io::Result<Self> {
        let tokens: Tokens = Arc::default();
        let config = StreamableHttpServerConfig::default();
        let cancel = config.cancellation_token.clone();
        let handler = Handler { engine, tokens: tokens.clone() };
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<io::Result<(u16, tokio::runtime::Handle)>>();
        let shutdown = cancel.clone();

        std::thread::Builder::new().name("zyvro-mcp".into()).spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::bind(("127.0.0.1", 0)).await {
                    Ok(listener) => listener,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let port = listener.local_addr().map(|a| (a.port(), tokio::runtime::Handle::current()));
                // Une demande de permission peut attendre l'humain longtemps : la
                // session MCP ne doit pas être fermée au bout de 5 minutes de silence
                // (valeur par défaut de rmcp), seulement après une journée.
                let mut sessions = LocalSessionManager::default();
                sessions.session_config.keep_alive = Some(std::time::Duration::from_secs(24 * 3600));
                let service = StreamableHttpService::new(move || Ok(handler.clone()), Arc::new(sessions), config);
                let router = axum::Router::new().nest_service("/mcp", service);
                let _ = ready_tx.send(port);
                let _ = axum::serve(listener, router).with_graceful_shutdown(shutdown.cancelled_owned()).await;
            });
        })?;

        let (port, runtime) = ready_rx
            .recv()
            .map_err(|_| io::Error::other("le serveur MCP s’est arrêté au démarrage"))??;
        let access = McpAccess { url: format!("http://127.0.0.1:{port}/mcp"), tokens };
        Ok(Self { access, cancel, runtime })
    }

    pub fn url(&self) -> String {
        self.access.url.clone()
    }

    pub fn access(&self) -> McpAccess {
        self.access.clone()
    }

    /// Crée un jeton pour `actor`. À passer à l'agent dans sa configuration MCP.
    pub fn grant(&self, actor: Actor) -> String {
        self.access.grant(actor)
    }

    pub fn revoke(&self, token: &str) {
        self.access.revoke(token);
    }

    /// Le runtime du serveur, où tournent aussi les agents (un seul thread).
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Un jeton imprévisible : 128 bits tirés des graines aléatoires du système
/// (sans dépendance de plus).
pub fn random_token() -> String {
    let part = || {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.finish()
    };
    format!("zyv_{:016x}{:016x}", part(), part())
}

#[derive(Clone)]
struct Handler {
    engine: Arc<Engine>,
    tokens: Tokens,
}

impl Handler {
    fn actor(&self, context: &RequestContext<RoleServer>) -> Option<Actor> {
        let parts = context.extensions.get::<http::request::Parts>()?;
        let header = parts.headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
        let token = header.strip_prefix("Bearer ").unwrap_or(header).trim();
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).get(token).cloned()
    }
}

fn tool_list() -> Vec<Tool> {
    tools::catalog()
        .into_iter()
        .map(|spec| {
            let mut tool = Tool::new(spec.name, spec.description, Arc::new(spec.input_schema()));
            tool.title = Some(spec.title.to_owned());
            tool
        })
        .collect()
}

fn text_error(message: String) -> CallToolResponse {
    CallToolResponse::Complete(CallToolResult::error(vec![ContentBlock::text(message)]))
}

/// La réponse à une demande de permission, telle que Claude Code la lit : un
/// seul bloc de texte qui porte le JSON (`behavior`, `updatedInput` ou `message`).
fn permission_result(value: &Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("zyvro", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tool_list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(actor) = self.actor(&context) else {
            return Ok(text_error("jeton Atlas Editor absent ou inconnu : cet agent n’a pas été lancé par Atlas Editor".into()));
        };
        let input = request.arguments.map(Value::Object).unwrap_or(Value::Null);
        let result = match request.name.as_ref() {
            tools::DECISION_WAIT => self.engine.wait_decision(&actor, input).await,
            tools::PERMISSION_REQUEST => {
                // Claude Code (2.1.334) n'accepte comme réponse à une demande de
                // permission qu'un seul bloc de texte : sans `structuredContent`,
                // sinon chaque commande soumise à permission échoue.
                return Ok(match self.engine.permission_request(&actor, input, context.ct.cancelled()).await {
                    Ok(value) => CallToolResponse::Complete(permission_result(&value)),
                    Err(e) => text_error(e.to_string()),
                });
            }
            name => self.engine.call(&actor, name, input),
        };
        Ok(match result {
            Ok(value) => CallToolResponse::Complete(CallToolResult::structured(value)),
            Err(e) => text_error(e.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_reply_is_a_single_text_block() {
        let reply = serde_json::json!({ "behavior": "allow", "updatedInput": { "command": "cargo test" } });
        let wire = serde_json::to_value(permission_result(&reply)).unwrap();
        assert!(wire.get("structuredContent").is_none(), "{wire}");
        let content = wire["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        assert_eq!(serde_json::from_str::<Value>(content[0]["text"].as_str().unwrap()).unwrap(), reply);
    }
}
