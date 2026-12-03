//! Lance les vérifications du projet (build, tests, format) dans le worktree
//! d'une tâche, sur ce qui est commité : rien si le worktree a des
//! modifications non commitées, puisque seul le commité sera relu et fusionné.
//!
//! La sortie complète va sur disque ; seule sa fin est gardée dans le journal.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;
use zyvro_core::checks::{self, CheckResult, CheckRun, CheckStatus, Checks, Scope};

use crate::engine::now_ms;

/// Une commande de vérification au plus, par défaut ; au-delà, elle est
/// arrêtée (`ZYVRO_CHECK_TIMEOUT`, en minutes, pour un gros workspace).
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Les commandes devinées d'après les fichiers à la racine du projet.
pub fn detect_in(root: &Path) -> Checks {
    checks::detect(|name| std::fs::read_to_string(root.join(name)).ok())
}

/// Lance les vérifications dans `workdir`, sur le commit `commit` de la
/// branche, limitées à `scope` pour les commandes qui le demandent ; la
/// sortie complète est ajoutée à `log`.
pub async fn run(workdir: &Path, commit: String, checks: &Checks, scope: &Scope, log: &Path, timeout: Duration) -> CheckRun {
    let dirty = {
        let dir = workdir.to_path_buf();
        tokio::task::spawn_blocking(move || crate::git::has_uncommitted_work(&dir)).await.unwrap_or(true)
    };
    if dirty {
        return CheckRun { commit, dirty: true, results: Vec::new(), at: now_ms() };
    }
    if let Some(dir) = log.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let mut results = Vec::new();
    let mut build_failed = false;
    for (gate, command) in checks.commands() {
        if build_failed && gate == zyvro_core::work::GateKind::Tests {
            results.push(CheckResult { gate, command: command.to_owned(), status: CheckStatus::Skipped, duration_ms: 0, output: String::new() });
            continue;
        }
        let Some(command) = scope.expand(command) else {
            results.push(CheckResult { gate, command: command.to_owned(), status: CheckStatus::Unneeded, duration_ms: 0, output: String::new() });
            continue;
        };
        let started = Instant::now();
        let (status, output) = run_one(workdir, &command, log, timeout).await;
        if gate == zyvro_core::work::GateKind::Build && status != CheckStatus::Passed {
            build_failed = true;
        }
        results.push(CheckResult {
            gate,
            command,
            status,
            duration_ms: started.elapsed().as_millis() as u64,
            output: if status == CheckStatus::Passed { String::new() } else { checks::tail(&output) },
        });
    }
    CheckRun { commit, dirty: false, results, at: now_ms() }
}

/// Une seule commande de vérification dans `dir` (la vérification de la
/// branche principale après une fusion), sans exiger un dossier propre.
pub async fn run_command(dir: &Path, gate: zyvro_core::work::GateKind, command: &str, log: &Path, timeout: Duration) -> CheckResult {
    if let Some(parent) = log.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let started = Instant::now();
    let (status, output) = run_one(dir, command, log, timeout).await;
    CheckResult {
        gate,
        command: command.to_owned(),
        status,
        duration_ms: started.elapsed().as_millis() as u64,
        output: if status == CheckStatus::Passed { String::new() } else { checks::tail(&output) },
    }
}

/// Une commande, par le shell du système ; sa sortie (stdout et stderr mêlés)
/// est ajoutée au journal, puis relue pour en garder la fin.
async fn run_one(workdir: &Path, command: &str, log: &Path, timeout: Duration) -> (CheckStatus, String) {
    let file = match std::fs::OpenOptions::new().create(true).append(true).open(log) {
        Ok(mut f) => {
            use std::io::Write;
            let _ = writeln!(f, "\n$ {command}");
            f
        }
        Err(e) => return (CheckStatus::Failed, format!("journal impossible à ouvrir : {e}")),
    };
    let start = file.metadata().map(|m| m.len()).unwrap_or(0);
    let (Ok(out), Ok(err)) = (file.try_clone(), file.try_clone()) else {
        return (CheckStatus::Failed, "journal impossible à partager".to_owned());
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.arg("/C").raw_arg(command);
        // Pas de fenêtre de console.
        c.creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    if let Some(limit) = crate::git::ceiling(workdir) {
        cmd.env("GIT_CEILING_DIRECTORIES", limit);
    }
    cmd.current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err))
        // Sorties sans couleurs ni attente d'un terminal.
        .env("CI", "true")
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CARGO_TERM_COLOR", "never")
        .kill_on_drop(true);
    crate::job::prepare(&mut cmd);
    let status = match cmd.spawn() {
        Err(e) => (CheckStatus::Failed, Some(format!("la commande n’a pas pu démarrer : {e}"))),
        Ok(mut child) => {
            crate::job::adopt(&child);
            let pid = child.id();
            let status = match tokio::time::timeout(timeout, child.wait()).await {
                Ok(Ok(s)) if s.success() => (CheckStatus::Passed, None),
                Ok(Ok(s)) => (CheckStatus::Failed, s.code().map(|c| format!("code de sortie {c}"))),
                Ok(Err(e)) => (CheckStatus::Failed, Some(e.to_string())),
                Err(_) => {
                    kill_tree(&child);
                    crate::job::kill(&mut child).await;
                    (CheckStatus::TimedOut, Some(format!("arrêtée après {} min", timeout.as_secs() / 60)))
                }
            };
            crate::job::forget(pid);
            status
        }
    };
    drop(file);
    let mut output = read_from(log, start);
    if let Some(note) = status.1 {
        output.push_str(&format!("\n[{note}]"));
    }
    (status.0, output)
}

/// Arrête aussi ce que la commande a lancé (le shell n'est qu'un intermédiaire).
fn kill_tree(child: &tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(not(windows))]
    let _ = child;
}

fn read_from(log: &Path, offset: u64) -> String {
    let mut text = Vec::new();
    if let Ok(mut f) = std::fs::File::open(log)
        && f.seek(SeekFrom::Start(offset)).is_ok()
    {
        let _ = f.read_to_end(&mut text);
    }
    String::from_utf8_lossy(&text).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zyvro_core::work::GateKind;

    fn repo(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("zyvro-checks-{name}-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "zyvro@example.invalid"]);
        git(&["config", "user.name", "Atlas Editor"]);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a"]);
        dir
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runs_what_is_committed_and_keeps_the_failure() {
        let dir = repo("run");
        let log = dir.join("checks.log");
        let checks = Checks {
            build: Some("echo construit".into()),
            tests: Some("echo un test casse && exit 3".into()),
            format: None,
            after_merge: None,
        };
        // Le journal lui-même rendrait le worktree « sale » : on l'ignore comme .zyvro/.
        std::fs::write(dir.join(".git").join("info").join("exclude"), "checks.log\n").unwrap();
        let all = Scope::Workspace;
        let first = run(&dir, "abc".into(), &checks, &all, &log, CHECK_TIMEOUT).await;
        assert!(!first.dirty);
        assert_eq!(first.results.iter().map(|r| (r.gate, r.status)).collect::<Vec<_>>(), vec![
            (GateKind::Build, CheckStatus::Passed),
            (GateKind::Tests, CheckStatus::Failed)
        ]);
        assert!(first.results[1].output.contains("un test casse"), "{}", first.results[1].output);
        assert!(first.results[1].output.contains("code de sortie 3"));
        assert!(std::fs::read_to_string(&log).unwrap().contains("$ echo construit"));

        // Un build cassé : les tests ne sont pas lancés. Une commande trop longue est arrêtée.
        let broken = Checks { build: Some("exit 1".into()), tests: Some("echo jamais".into()), format: None, after_merge: None };
        let run2 = run(&dir, "abc".into(), &broken, &all, &log, CHECK_TIMEOUT).await;
        assert_eq!(run2.results[1].status, CheckStatus::Skipped);
        let slow = Checks { build: None, tests: Some("ping -n 30 127.0.0.1 > nul || sleep 30".into()), format: None, after_merge: None };
        let run3 = run(&dir, "abc".into(), &slow, &all, &log, Duration::from_millis(500)).await;
        // Une commande limitée aux crates touchées, quand la tâche n'en touche aucune.
        let scoped = Checks { build: None, tests: Some("echo {packages}".into()), format: None, after_merge: None };
        let none = run(&dir, "abc".into(), &scoped, &Scope::Nothing, &log, CHECK_TIMEOUT).await;
        assert_eq!(none.results[0].status, CheckStatus::Unneeded);
        assert!(none.passed());
        let some = run(&dir, "abc".into(), &scoped, &Scope::Packages(vec!["kage_core".into()]), &log, CHECK_TIMEOUT).await;
        assert_eq!(some.results[0].command, "echo -p kage_core");
        assert_eq!(run3.results[0].status, CheckStatus::TimedOut);

        // Des modifications non commitées : rien n'est lancé.
        std::fs::write(dir.join("a.txt"), "changé").unwrap();
        let dirty = run(&dir, "abc".into(), &checks, &all, &log, CHECK_TIMEOUT).await;
        assert!(dirty.dirty && dirty.results.is_empty());
        // Un nouveau fichier jamais ajouté (le test écrit par la session) aussi ;
        // ce que .gitignore écarte, non.
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap();
        git(&["checkout", "--", "a.txt"]);
        std::fs::write(dir.join("nouveau_test.rs"), "#[test] fn t() {}").unwrap();
        assert!(run(&dir, "abc".into(), &checks, &all, &log, CHECK_TIMEOUT).await.dirty, "un fichier non suivi n’est pas commité");
        std::fs::remove_file(dir.join("nouveau_test.rs")).unwrap();
        std::fs::write(dir.join(".git").join("info").join("exclude"), "checks.log\n/target/\n").unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("target").join("build.o"), "x").unwrap();
        assert!(!run(&dir, "abc".into(), &checks, &all, &log, CHECK_TIMEOUT).await.dirty, "les artefacts ignorés ne comptent pas");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn detects_this_workspace() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(detect_in(root).tests.as_deref(), Some("cargo test"));
    }
}
