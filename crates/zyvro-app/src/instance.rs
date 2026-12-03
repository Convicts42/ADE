//! Une seule instance d'Atlas Editor : relancer `zyvro <dossier>` pendant qu'il
//! tourne ouvre ce dossier dans un onglet de la fenêtre existante (et la
//! ramène), au lieu d'une seconde instance qui se disputerait les projets.
//!
//! L'instance qui tourne écoute sur un port local ; le port et un jeton sont
//! dans `instance.json` (dossier de [`crate::platform::app_dir`]), lisible par toi seul. Une demande sans
//! le bon jeton est ignorée.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Ce qu'une autre ouverture demande : montrer la fenêtre, et ouvrir ce dossier s'il y en a un.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Request {
    token: String,
    pub(crate) open: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct Card {
    port: u16,
    token: String,
}

static PENDING: Mutex<Vec<Request>> = Mutex::new(Vec::new());

fn card_file() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) { "instance-dev.json" } else { "instance.json" };
    Some(crate::platform::app_dir()?.join(name))
}

/// Une instance tourne déjà : lui confie `open` et renvoie vrai (celle-ci
/// n'a plus qu'à s'arrêter). Faux si personne ne répond.
pub(crate) fn hand_over(open: Option<PathBuf>) -> bool {
    let Some(card) = card_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str::<Card>(&t).ok()) else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], card.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let open = open.map(|p| std::fs::canonicalize(&p).unwrap_or(p));
    let Ok(line) = serde_json::to_string(&Request { token: card.token, open }) else { return false };
    if stream.write_all(format!("{line}\n").as_bytes()).is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == "ok"
}

/// Devient l'instance qui répond : écoute sur un port local et le note.
pub(crate) fn listen() {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else { return };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return };
    let token = zyvro_engine::mcp::random_token();
    if let Some(file) = card_file() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, serde_json::to_string(&Card { port, token: token.clone() }).unwrap_or_default());
    }
    let _ = std::thread::Builder::new().name("zyvro-instance".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let Ok(mut reader) = stream.try_clone().map(BufReader::new) else { continue };
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let Ok(request) = serde_json::from_str::<Request>(line.trim()) else { continue };
            if request.token != token {
                continue;
            }
            PENDING.lock().unwrap_or_else(|p| p.into_inner()).push(request);
            let mut stream = stream;
            let _ = stream.write_all(b"ok\n");
        }
    });
}

/// Un dossier que le système demande d'ouvrir (macOS : déposé sur l'icône du
/// Dock, « Ouvrir avec », `open -a "Atlas Editor" dossier`) : traité comme une demande
/// d'une autre instance.
pub(crate) fn open_here(folder: PathBuf) {
    PENDING.lock().unwrap_or_else(|p| p.into_inner()).push(Request { token: String::new(), open: Some(folder) });
}

/// Les demandes arrivées depuis le dernier relevé.
pub(crate) fn take() -> Vec<Request> {
    std::mem::take(&mut *PENDING.lock().unwrap_or_else(|p| p.into_inner()))
}

/// L'instance s'arrête : plus de carte à suivre.
pub(crate) fn forget() {
    if let Some(file) = card_file() {
        let _ = std::fs::remove_file(file);
    }
}
