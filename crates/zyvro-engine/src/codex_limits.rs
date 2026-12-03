//! Les limites du forfait Codex, lues auprès de son app-server
//! (`codex app-server`, JSON-RPC sur l'entrée standard) : `codex exec` ne les
//! donne pas. Une lecture prend environ une seconde et ne consomme rien ; le
//! processus s'arrête aussitôt la réponse reçue.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

/// Au-delà, la lecture est abandonnée.
pub const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// La réponse de `account/rateLimits/read`, telle quelle.
pub async fn read(codex: &str, timeout: Duration) -> Result<Value, String> {
    let mut cmd = Command::new(codex);
    cmd.arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    crate::job::prepare(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Codex n’a pas pu démarrer ({e})"))?;
    crate::job::adopt(&child);
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("Codex n’a pas ouvert ses entrées-sorties".into());
    };
    let requests = [
        json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "zyvro", "title": "Atlas Editor", "version": env!("CARGO_PKG_VERSION") } } }),
        json!({ "method": "initialized" }),
        json!({ "id": 2, "method": "account/rateLimits/read", "params": null }),
    ];
    for request in requests {
        stdin.write_all(format!("{request}\n").as_bytes()).await.map_err(|e| format!("Codex ne répond pas ({e})"))?;
    }
    let mut lines = BufReader::new(stdout).lines();
    let answer = tokio::time::timeout(timeout, async {
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if message["id"] != 2 {
                continue;
            }
            return match message.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("erreur inconnue").to_owned()),
                None => Ok(message["result"].clone()),
            };
        }
        Err("Codex s’est arrêté sans répondre".to_owned())
    })
    .await
    .unwrap_or_else(|_| Err("Codex n’a pas répondu à temps".to_owned()));
    crate::job::kill(&mut child).await;
    answer
}
