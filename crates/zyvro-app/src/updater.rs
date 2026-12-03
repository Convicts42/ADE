//! Les mises à jour de Zyvro, depuis les releases GitHub de son dépôt.
//!
//! Toutes les 6 heures (et sur demande), Zyvro regarde la dernière release
//! du dépôt avec le GitHub CLI déjà connecté (`gh`) : le dépôt est privé, et
//! aucun jeton n'est rangé dans l'app. Une version plus récente est
//! téléchargée et dépliée en arrière-plan, dans le dossier des réglages
//! (`updates/<version>`). Elle s'installe quand tu quittes Zyvro, ou tout de
//! suite avec « Redémarrer » : les fichiers de l'app sont remplacés (l'ancien
//! exécutable est seulement renommé, Windows ne laisse pas effacer un
//! programme qui tourne), puis le nouveau Zyvro attend que l'ancien ait rendu
//! ses projets avant de les rouvrir.
//!
//! Seule une version installée se met à jour : sous Windows, `zyvro.exe` à
//! côté de `zyvro-serve.exe` hors d'un dossier `target` ; sous macOS, dans un
//! `Zyvro.app`. Les builds de développement ne bougent pas.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Le dépôt des releases : celui de Zyvro, ou celui donné au build.
pub(crate) const REPO: &str = match option_env!("ZYVRO_UPDATE_REPO") {
    Some(repo) => repo,
    None => "Convicts42/ADE",
};
/// La version qui tourne.
pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Entre deux vérifications.
const EVERY: Duration = Duration::from_secs(6 * 3600);

/// Où en sont les mises à jour, pour la barre d'état et les Réglages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UpdateState {
    /// Pas de mise à jour automatique ici, et pourquoi.
    Off(String),
    Checking,
    UpToDate,
    Downloading(String),
    /// Téléchargée et dépliée : elle s'installe en quittant, ou au redémarrage.
    Ready(String),
    Failed(String),
}

impl UpdateState {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Off(why) => format!("Désactivées : {why}."),
            Self::Checking => "Vérification en cours…".to_owned(),
            Self::UpToDate => format!("À jour : {CURRENT} est la dernière version publiée."),
            Self::Downloading(v) => format!("Téléchargement de la version {v}…"),
            Self::Ready(v) => format!("La version {v} est prête : elle s’installe quand tu quittes Zyvro, ou maintenant avec « Redémarrer »."),
            Self::Failed(why) => format!("La dernière vérification a échoué : {why}"),
        }
    }
}

/// Ce qui est installé, et donc à remplacer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Install {
    /// Le dossier de `zyvro.exe` et `zyvro-serve.exe`.
    Windows(PathBuf),
    /// Le paquet `Zyvro.app`.
    Mac(PathBuf),
}

struct Book {
    state: UpdateState,
    /// Le dossier déplié de la version prête (celui des .exe, ou le `Zyvro.app`).
    staged: Option<(String, PathBuf)>,
    /// Une version vient d'être prête : à annoncer une fois.
    news: Option<String>,
    /// « Vérifier maintenant » a été demandé.
    wake: bool,
}

static BOOK: Mutex<Book> = Mutex::new(Book { state: UpdateState::Checking, staged: None, news: None, wake: false });
static WAKE: Condvar = Condvar::new();

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|p| p.into_inner())
}

fn set_state(state: UpdateState) {
    book().state = state;
}

pub(crate) fn state() -> UpdateState {
    book().state.clone()
}

/// La version devenue prête depuis le dernier appel, s'il y en a une.
pub(crate) fn take_news() -> Option<String> {
    book().news.take()
}

/// Vérifie tout de suite, sans attendre les 6 heures.
pub(crate) fn check_now() {
    book().wake = true;
    WAKE.notify_all();
}

/// L'installation de cet exécutable ; `Err` : pourquoi elle ne se met pas à jour.
fn install() -> Result<Install, String> {
    if cfg!(debug_assertions) {
        return Err("version de développement".to_owned());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "macos") {
        let bundle = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf);
        return bundle.map(Install::Mac).ok_or_else(|| "Zyvro ne tourne pas depuis un Zyvro.app".to_owned());
    }
    if cfg!(windows) {
        let dir = exe.parent().ok_or("dossier introuvable")?.to_path_buf();
        if dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target")) || !dir.join("zyvro-serve.exe").exists() {
            return Err("cet exécutable n’est pas une version installée".to_owned());
        }
        return Ok(Install::Windows(dir));
    }
    Err("pas de paquet publié pour ce système".to_owned())
}

/// Le nom de l'archive de la release qui convient à ce système.
fn asset_suffix() -> &'static str {
    if cfg!(target_os = "macos") { "-macos-universal.zip" } else { "-windows-x64.zip" }
}

/// « v0.2.0 » plus récente que « 0.1.0 » ?
fn newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim().trim_start_matches('v').split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect() };
    let (a, b) = (parse(candidate), parse(current));
    !a.is_empty() && a > b
}

fn gh(args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).stdin(Stdio::null()).env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "le GitHub CLI (gh) n’est pas installé".to_owned() } else { e.to_string() })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// Lance la surveillance des mises à jour, dans son propre fil.
pub(crate) fn start() {
    let install = match install() {
        Ok(install) => install,
        Err(why) => {
            set_state(UpdateState::Off(why));
            return;
        }
    };
    let _ = std::thread::Builder::new().name("zyvro-mises-a-jour".into()).spawn(move || {
        // Laisse Zyvro démarrer (projets, agents) avant d'aller sur le réseau.
        std::thread::sleep(Duration::from_secs(20));
        loop {
            check(&install);
            let mut guard = book();
            if !guard.wake {
                guard = WAKE.wait_timeout_while(guard, EVERY, |b| !b.wake).map(|(g, _)| g).unwrap_or_else(|p| p.into_inner().0);
            }
            guard.wake = false;
        }
    });
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
}

fn check(install: &Install) {
    if matches!(state(), UpdateState::Ready(_)) {
        return;
    }
    set_state(UpdateState::Checking);
    let found = gh(&["release", "view", "--repo", REPO, "--json", "tagName,assets"]);
    let release: Release = match found {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(e) => return set_state(UpdateState::Failed(format!("réponse de gh illisible : {e}"))),
        },
        Err(e) if e.contains("release not found") => return set_state(UpdateState::UpToDate),
        Err(e) if e.contains("not installed") || e.contains("pas installé") => return set_state(UpdateState::Off(e)),
        Err(e) if e.contains("auth login") || e.contains("not logged") => return set_state(UpdateState::Off("le GitHub CLI n’est pas connecté (gh auth login)".to_owned())),
        Err(e) => return set_state(UpdateState::Failed(short(&e))),
    };
    let version = release.tag_name.trim_start_matches('v').to_owned();
    if !newer(&version, CURRENT) {
        return set_state(UpdateState::UpToDate);
    }
    let Some(asset) = release.assets.iter().find(|a| a.name.ends_with(asset_suffix())) else {
        return set_state(UpdateState::Failed(format!("la release {} n’a pas d’archive « *{} »", release.tag_name, asset_suffix())));
    };
    set_state(UpdateState::Downloading(version.clone()));
    match download(&release.tag_name, &asset.name, &version, install) {
        Ok(staged) => {
            let mut b = book();
            b.staged = Some((version.clone(), staged));
            b.news = Some(version.clone());
            b.state = UpdateState::Ready(version);
        }
        Err(e) => set_state(UpdateState::Failed(short(&e))),
    }
}

fn short(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or(text).trim();
    if line.chars().count() > 200 { format!("{}…", line.chars().take(200).collect::<String>()) } else { line.to_owned() }
}

fn updates_dir() -> Option<PathBuf> {
    crate::platform::app_dir().map(|d| d.join("updates"))
}

/// Télécharge l'archive et la déplie ; rend le dossier à installer.
fn download(tag: &str, asset: &str, version: &str, install: &Install) -> Result<PathBuf, String> {
    let dir = updates_dir().ok_or("dossier des réglages introuvable")?.join(version);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.display().to_string();
    gh(&["release", "download", tag, "--repo", REPO, "--pattern", asset, "--dir", &target, "--clobber"])?;
    let zip = dir.join(asset);
    let unpacked = dir.join("files");
    std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
    let status = match install {
        // ditto garde les attributs et la signature du paquet ; tar (bsdtar, livré avec Windows 10+) lit les zip.
        Install::Mac(_) => Command::new("ditto").arg("-x").arg("-k").arg(&zip).arg(&unpacked).status(),
        Install::Windows(_) => {
            let mut cmd = Command::new("tar");
            cmd.arg("-xf").arg(&zip).arg("-C").arg(&unpacked);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.status()
        }
    }
    .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("l’archive {asset} n’a pas pu être dépliée"));
    }
    let _ = std::fs::remove_file(&zip);
    staged_files(&unpacked, install).ok_or_else(|| format!("l’archive {asset} ne contient pas ce qu’il faut"))
}

/// Dans l'archive dépliée : le dossier des .exe (Windows), ou le `Zyvro.app` (macOS).
fn staged_files(unpacked: &Path, install: &Install) -> Option<PathBuf> {
    let candidates = std::iter::once(unpacked.to_path_buf()).chain(std::fs::read_dir(unpacked).ok()?.flatten().map(|e| e.path()));
    let all: Vec<PathBuf> = candidates.collect();
    match install {
        Install::Windows(_) => all.into_iter().find(|d| d.join("zyvro.exe").is_file() && d.join("zyvro-serve.exe").is_file()),
        Install::Mac(_) => all.into_iter().find(|d| d.extension().is_some_and(|e| e == "app") && d.join("Contents").join("MacOS").join("zyvro").is_file()),
    }
}

/// Une version est prête à s'installer.
pub(crate) fn ready() -> Option<String> {
    book().staged.as_ref().map(|(v, _)| v.clone())
}

/// Installe la version prête, s'il y en a une ; avec `relaunch`, lance la
/// nouvelle version, qui attendra la fin de celle-ci. À appeler juste avant
/// de quitter.
pub(crate) fn apply(relaunch: bool) -> Result<Option<String>, String> {
    let Some((version, staged)) = book().staged.clone() else { return Ok(None) };
    let install = install()?;
    let launched = swap(&install, &staged)?;
    book().staged = None;
    if relaunch {
        let pid = std::process::id().to_string();
        let spawned = match &install {
            Install::Windows(_) => {
                let mut cmd = Command::new(&launched);
                cmd.args(["--wait-pid", &pid]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP : elle survit à celle-ci.
                    cmd.creation_flags(0x0000_0008 | 0x0000_0200);
                }
                cmd.spawn()
            }
            Install::Mac(bundle) => Command::new("open").arg("-n").arg(bundle).args(["--args", "--wait-pid", &pid]).spawn(),
        };
        spawned.map_err(|e| format!("la version {version} est installée mais n’a pas pu se lancer : {e}"))?;
    }
    if let Some(dir) = updates_dir() {
        let _ = std::fs::remove_dir_all(dir.join(&version));
    }
    Ok(Some(version))
}

/// Remplace les fichiers installés par ceux de `staged` ; rend l'exécutable à relancer.
fn swap(install: &Install, staged: &Path) -> Result<PathBuf, String> {
    match install {
        Install::Windows(dir) => {
            let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
            for name in ["zyvro.exe", "zyvro-serve.exe"] {
                let target = dir.join(name);
                let old = dir.join(format!("{name}.old"));
                let _ = std::fs::remove_file(&old);
                // Une ancienne version encore en train de tourner garde son .old : un autre nom.
                let old = if old.exists() { dir.join(format!("{name}.{}.old", std::process::id())) } else { old };
                let result = (|| {
                    if target.exists() {
                        std::fs::rename(&target, &old)?;
                    }
                    std::fs::copy(staged.join(name), &target).map(|_| ())
                })();
                if let Err(e) = result {
                    // Rien à moitié fait : les anciens fichiers reprennent leur place.
                    for (target, old) in done.iter().chain([(target.clone(), old.clone())].iter()) {
                        if old.exists() {
                            let _ = std::fs::remove_file(target);
                            let _ = std::fs::rename(old, target);
                        }
                    }
                    return Err(format!("{name} n’a pas pu être remplacé : {e}"));
                }
                done.push((target, old));
            }
            Ok(dir.join("zyvro.exe"))
        }
        Install::Mac(bundle) => {
            let old = bundle.with_file_name("Zyvro.old.app");
            let _ = std::fs::remove_dir_all(&old);
            std::fs::rename(bundle, &old).map_err(|e| format!("{} n’a pas pu être remplacé : {e}", bundle.display()))?;
            let moved = std::fs::rename(staged, bundle).or_else(|_| {
                // Un autre volume : ditto copie le paquet avec ses attributs.
                Command::new("ditto").arg(staged).arg(bundle).status().map_err(|e| e.to_string()).and_then(|s| if s.success() { Ok(()) } else { Err("ditto a échoué".to_owned()) }).map_err(std::io::Error::other)
            });
            if let Err(e) = moved {
                let _ = std::fs::remove_dir_all(bundle);
                let _ = std::fs::rename(&old, bundle);
                return Err(format!("la nouvelle version n’a pas pu être mise en place : {e}"));
            }
            Ok(bundle.join("Contents").join("MacOS").join("zyvro"))
        }
    }
}

/// Au démarrage : les restes d'une mise à jour (anciens exécutables, ancien
/// paquet, téléchargements déjà installés).
pub(crate) fn clean_up() {
    if let Ok(install) = install() {
        match install {
            Install::Windows(dir) => {
                for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    if entry.file_name().to_string_lossy().ends_with(".old") {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            Install::Mac(bundle) => {
                let _ = std::fs::remove_dir_all(bundle.with_file_name("Zyvro.old.app"));
            }
        }
    }
    if let Some(dir) = updates_dir() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !newer(&entry.file_name().to_string_lossy(), CURRENT) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_release_is_taken() {
        assert!(newer("v0.2.0", "0.1.0"));
        assert!(newer("0.1.10", "0.1.9"), "numérique, pas alphabétique");
        assert!(newer("1.0.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
        assert!(!newer("nightly", "0.1.0"));
        assert!(newer("v0.2.0-beta", "0.1.0"));
    }

    #[test]
    fn a_windows_install_is_swapped_and_can_be_relaunched() {
        let root = std::env::temp_dir().join(format!("zyvro-maj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, unpacked) = (root.join("Programs").join("Zyvro"), root.join("files"));
        let staged = unpacked.join("Zyvro-0.2.0-windows-x64");
        for d in [&dir, &staged] {
            std::fs::create_dir_all(d).unwrap();
        }
        for name in ["zyvro.exe", "zyvro-serve.exe"] {
            std::fs::write(dir.join(name), "ancienne").unwrap();
            std::fs::write(staged.join(name), "nouvelle").unwrap();
        }
        let install = Install::Windows(dir.clone());
        assert_eq!(staged_files(&unpacked, &install), Some(staged.clone()), "le dossier dans l'archive");
        let exe = swap(&install, &staged).unwrap();
        assert_eq!(exe, dir.join("zyvro.exe"));
        assert_eq!(std::fs::read_to_string(dir.join("zyvro.exe")).unwrap(), "nouvelle");
        assert_eq!(std::fs::read_to_string(dir.join("zyvro-serve.exe")).unwrap(), "nouvelle");
        assert_eq!(std::fs::read_to_string(dir.join("zyvro.exe.old")).unwrap(), "ancienne", "l'ancien est renommé, pas effacé");
        // Une archive incomplète n'est pas prise.
        std::fs::remove_file(staged.join("zyvro-serve.exe")).unwrap();
        assert_eq!(staged_files(&unpacked, &install), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
