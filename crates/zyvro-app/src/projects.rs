//! Plusieurs projets ouverts à la fois. Chacun garde son moteur, son serveur
//! MCP et ses agents, qui continuent de travailler quand il n'est pas à
//! l'écran ; un onglet de la barre de titre par projet. La liste des projets
//! ouverts est retenue d'un lancement à l'autre (`projects.json`, dans
//! [`crate::platform::app_dir`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zyvro_engine::{AgentsConfig, Engine, McpServer, Orchestrator};

use crate::workspace::View;

/// Projets ouverts en même temps, au plus : chacun a son serveur et ses agents.
pub(crate) const MAX_OPEN: usize = 8;

/// Un projet ouvert : son moteur, son serveur MCP, ses agents.
pub(crate) struct Opened {
    pub(crate) engine: Arc<Engine>,
    pub(crate) mcp: McpServer,
    pub(crate) agents: Orchestrator,
    /// Ce qu'il montrait quand on l'a quitté.
    pub(crate) view: Option<View>,
}

/// Un onglet : le projet actif a ses parties dans le Workspace (`held` vide),
/// les autres les gardent ici.
pub(crate) struct Slot {
    pub(crate) root: PathBuf,
    pub(crate) name: String,
    pub(crate) held: Option<Opened>,
}

/// Ouvre un projet : son journal, son serveur MCP, ses agents.
pub(crate) fn open(root: &Path) -> Result<Opened, String> {
    let engine = Engine::open(root).map_err(|e| e.to_string())?;
    let mcp = McpServer::start(engine.clone()).map_err(|e| format!("serveur MCP : {e}"))?;
    let agents = Orchestrator::start(engine.clone(), &mcp, AgentsConfig::default());
    if cfg!(debug_assertions) {
        println!("projet   {}", engine.root().display());
        println!("url      {}", mcp.url());
        println!("humain   {}", mcp.grant(zyvro_core::Actor::Human));
    }
    Ok(Opened { engine, mcp, agents, view: None })
}

/// Le même dossier, quelle que soit la façon de l'écrire.
pub(crate) fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    norm(a) == norm(b)
}

/// Tes préférences d'affichage, retenues d'un lancement à l'autre.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Prefs {
    #[serde(default)]
    pub(crate) zoom: Option<u16>,
    #[serde(default)]
    pub(crate) dnd: bool,
    #[serde(default)]
    pub(crate) reduce_motion: bool,
    #[serde(default)]
    pub(crate) shells_h: Option<f32>,
    #[serde(default)]
    pub(crate) settings_tab: Option<String>,
}

/// Ce qui est retenu d'un lancement à l'autre.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Remembered {
    #[serde(default)]
    pub(crate) open: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) active: Option<PathBuf>,
    /// Les largeurs des panneaux tirées à la main.
    #[serde(default)]
    pub(crate) widths: Widths,
    /// La fenêtre de la dernière fois : position, taille, agrandie ou non.
    #[serde(default)]
    pub(crate) window: Option<WindowState>,
    /// La dernière fois que tu as eu chaque projet sous les yeux (ms Unix) :
    /// au retour, ce qui s'est passé depuis t'est résumé.
    #[serde(default)]
    pub(crate) seen: std::collections::BTreeMap<PathBuf, u64>,
    /// Ce qui était écrit et pas encore envoyé, par projet puis par fil (« I-3 », « new »).
    #[serde(default)]
    pub(crate) drafts: std::collections::BTreeMap<PathBuf, std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub(crate) prefs: Prefs,
    /// La vue que montrait chaque projet (« I-3 », « screen:Costs »…), rouverte au lancement.
    #[serde(default)]
    pub(crate) last_view: std::collections::BTreeMap<PathBuf, String>,
    /// Les projets fermés récemment, le plus récent d'abord.
    #[serde(default)]
    pub(crate) recent: Vec<PathBuf>,
}

/// Projets récents retenus, au plus.
pub(crate) const RECENT_MAX: usize = 10;

/// Change ce qui est retenu, et l'écrit seulement si quelque chose a changé.
pub(crate) fn change(f: impl FnOnce(&mut Remembered)) {
    let before = remembered();
    let mut data = before.clone();
    f(&mut data);
    if data != before {
        write(&data);
    }
}

/// La place de la fenêtre (px logiques) ; `maximized` : agrandie, les
/// dimensions sont alors celles qu'elle retrouve en sortant de l'agrandissement.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub(crate) struct WindowState {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    #[serde(default)]
    pub(crate) maximized: bool,
}

impl WindowState {
    /// Une place plausible : assez grande, pas celle d'une fenêtre réduite
    /// (Windows la range alors loin hors de l'écran).
    pub(crate) fn plausible(&self) -> bool {
        [self.x, self.y, self.w, self.h].iter().all(|v| v.is_finite()) && self.w >= 480. && self.h >= 320. && self.x > -10_000. && self.y > -10_000.
    }
}

/// Les largeurs des panneaux (px à 100 %) ; `None` : la largeur par défaut.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub(crate) struct Widths {
    #[serde(default)]
    pub(crate) sidebar: Option<f32>,
    #[serde(default)]
    pub(crate) progress: Option<f32>,
    #[serde(default)]
    pub(crate) review: Option<f32>,
}

fn file() -> Option<PathBuf> {
    // Les versions de développement ne touchent pas à la liste de la version installée.
    let name = if cfg!(debug_assertions) { "projects-dev.json" } else { "projects.json" };
    Some(crate::platform::app_dir()?.join(name))
}

pub(crate) fn remembered() -> Remembered {
    file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub(crate) fn remember(slots: &[Slot], active: usize) {
    let data = Remembered {
        open: slots.iter().map(|s| s.root.clone()).collect(),
        active: slots.get(active).map(|s| s.root.clone()),
        ..remembered()
    };
    write(&data);
}

/// Retient la place de la fenêtre, sans toucher au reste.
pub(crate) fn remember_window(window: WindowState) {
    let mut data = remembered();
    if window.plausible() && data.window != Some(window) {
        data.window = Some(window);
        write(&data);
    }
}

/// Retient quand tu as vu chaque projet, sans toucher au reste.
pub(crate) fn remember_seen(seen: &std::collections::BTreeMap<PathBuf, u64>) {
    let mut data = remembered();
    if &data.seen != seen {
        data.seen = seen.clone();
        write(&data);
    }
}

/// Retient les brouillons de tous les projets, sans toucher au reste.
pub(crate) fn remember_drafts(drafts: &std::collections::HashMap<PathBuf, std::collections::HashMap<View, String>>) {
    let kept: std::collections::BTreeMap<PathBuf, std::collections::BTreeMap<String, String>> = drafts
        .iter()
        .map(|(root, views)| (root.clone(), views.iter().filter(|(_, t)| !t.trim().is_empty()).filter_map(|(v, t)| Some((v.key()?, t.clone()))).collect()))
        .filter(|(_, views): &(PathBuf, std::collections::BTreeMap<String, String>)| !views.is_empty())
        .collect();
    let mut data = remembered();
    if data.drafts != kept {
        data.drafts = kept;
        write(&data);
    }
}

/// Les brouillons retenus, prêts pour les champs.
pub(crate) fn drafts_at_launch(data: &Remembered) -> std::collections::HashMap<PathBuf, std::collections::HashMap<View, String>> {
    data.drafts.iter().map(|(root, views)| (root.clone(), views.iter().filter_map(|(k, t)| Some((View::from_key(k)?, t.clone()))).collect())).collect()
}

/// Retient les largeurs des panneaux, sans toucher à la liste des projets.
pub(crate) fn remember_widths(widths: Widths) {
    let mut data = remembered();
    if data.widths != widths {
        data.widths = widths;
        write(&data);
    }
}

fn write(data: &Remembered) {
    let Some(path) = file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(data) {
        let _ = std::fs::write(path, text);
    }
}

/// Les projets à ouvrir au lancement, dans l'ordre des onglets, et lequel
/// montrer : ceux de la dernière fois (s'ils existent encore), plus celui de
/// la ligne de commande, qui passe devant les yeux.
pub(crate) fn at_launch(argument: Option<PathBuf>, last: Remembered) -> (Vec<PathBuf>, usize) {
    let mut roots: Vec<PathBuf> = Vec::new();
    for root in last.open.into_iter().filter(|p| p.join(".zyvro").exists() || p.join(".git").exists()) {
        if !roots.iter().any(|r| same(r, &root)) {
            roots.push(root);
        }
    }
    roots.truncate(MAX_OPEN);
    let shown = match argument {
        Some(arg) => match roots.iter().position(|r| same(r, &arg)) {
            Some(i) => i,
            None => {
                roots.push(arg);
                roots.len() - 1
            }
        },
        None => last.active.and_then(|a| roots.iter().position(|r| same(r, &a))).unwrap_or(0),
    };
    if roots.is_empty() {
        roots.push(PathBuf::from("."));
    }
    (roots, shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_keep_their_thread_from_one_launch_to_the_next() {
        use zyvro_core::Destination;
        for view in [View::NewIntent, View::Intent("I-12".parse().unwrap()), View::Screen(Destination::Costs)] {
            assert_eq!(View::from_key(&view.key().unwrap()), Some(view));
        }
        assert_eq!(View::from_key("n'importe quoi"), None);
        let data = Remembered {
            drafts: [(PathBuf::from("p"), [("I-3".to_owned(), "à finir".to_owned()), ("??".to_owned(), "perdu".to_owned())].into())].into(),
            ..Remembered::default()
        };
        let back = drafts_at_launch(&data);
        assert_eq!(back[&PathBuf::from("p")].get(&View::Intent("I-3".parse().unwrap())).map(String::as_str), Some("à finir"));
        assert_eq!(back[&PathBuf::from("p")].len(), 1, "une clé illisible est ignorée");
    }

    #[test]
    fn the_projects_of_last_time_come_back() {
        let dir = std::env::temp_dir().join(format!("zyvro-projets-{}", std::process::id()));
        let (a, b, gone) = (dir.join("a"), dir.join("b"), dir.join("parti"));
        for p in [&a, &b] {
            std::fs::create_dir_all(p.join(".git")).unwrap();
        }
        let last = || Remembered { open: vec![a.clone(), gone.clone(), b.clone(), a.clone()], active: Some(b.clone()), ..Remembered::default() };
        assert_eq!(at_launch(None, last()), (vec![a.clone(), b.clone()], 1), "le dossier disparu et le doublon partent ; b reste à l'écran");
        let c = dir.join("c");
        std::fs::create_dir_all(c.join(".git")).unwrap();
        assert_eq!(at_launch(Some(c.clone()), last()), (vec![a.clone(), b.clone(), c.clone()], 2), "la ligne de commande s'ajoute et passe devant");
        assert_eq!(at_launch(Some(a.clone()), last()).1, 0, "déjà ouvert : on le montre");
        assert_eq!(at_launch(None, Remembered::default()), (vec![PathBuf::from(".")], 0), "première fois : le dossier courant");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn la_place_de_la_fenetre_se_relit() {
        let old: Remembered = serde_json::from_str(r#"{"open":[],"active":null}"#).unwrap();
        assert_eq!(old.window, None, "un fichier plus ancien ne la retient pas");
        let w = WindowState { x: 40., y: 30., w: 1280., h: 800., maximized: true };
        let text = serde_json::to_string(&Remembered { window: Some(w), ..Remembered::default() }).unwrap();
        assert_eq!(serde_json::from_str::<Remembered>(&text).unwrap().window, Some(w));
        assert!(!WindowState { x: -32_000., y: -32_000., w: 160., h: 28., maximized: false }.plausible(), "une fenêtre réduite ne compte pas");
    }
}
