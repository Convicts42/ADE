//! Git, côté moteur : le diff d'une tâche, sa fusion, le nettoyage.
//!
//! Chaque tâche travaille sur sa branche `zyvro/T-n`, dans son worktree
//! `.zyvro/worktrees/T-n`. La revue montre le diff de cette branche depuis son
//! point de départ ; la fusion se fait dans la branche courante du projet,
//! seulement si elle est propre, et s'annule entièrement en cas de conflit.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use zyvro_core::diff::{FileDiff, parse_unified};
use zyvro_core::ids::TaskId;

use crate::engine::DATA_DIR;

pub fn task_branch(task: TaskId) -> String {
    format!("zyvro/{task}")
}

pub fn worktree_dir(root: &Path, task: TaskId) -> PathBuf {
    root.join(DATA_DIR).join("worktrees").join(task.to_string())
}

fn git(root: &Path, args: &[&str]) -> std::io::Result<Output> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(root).args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console.
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output()
}

/// La sortie standard si Git réussit, sinon son message d'erreur.
fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(root, args).map_err(|e| format!("git introuvable : {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() { format!("git {} a échoué", args.join(" ")) } else { err })
    }
}

pub fn branch_exists(root: &Path, branch: &str) -> bool {
    git_text(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok()
}

/// Les fichiers que la branche d'une tâche a changés depuis son point de départ.
pub fn changed_files(root: &Path, task: TaskId) -> Result<Vec<String>, String> {
    let range = format!("HEAD...{}", task_branch(task));
    git_text(root, &["diff", "--name-only", "--no-renames", &range]).map(|t| t.lines().map(str::to_owned).collect())
}

/// Le dernier commit de la branche d'une tâche.
pub fn branch_head(root: &Path, task: TaskId) -> Option<String> {
    git_text(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", task_branch(task))]).ok().map(|s| s.trim().to_owned())
}

/// Des fichiers suivis par Git ont des modifications non commitées. Les
/// fichiers non suivis (artefacts de build…) ne comptent pas.
pub fn is_dirty(dir: &Path) -> bool {
    git_text(dir, &["status", "--porcelain", "--untracked-files=no"]).map_or(true, |s| !s.trim().is_empty())
}

/// La branche courante du projet, si elle en a une (pas de HEAD détachée).
pub fn current_branch(root: &Path) -> Option<String> {
    git_text(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().map(|s| s.trim().to_owned())
}

/// Le diff de la branche de la tâche depuis son point de départ.
pub fn task_diff(root: &Path, task: TaskId) -> Result<Vec<FileDiff>, String> {
    task_diff_text(root, task).map(|text| parse_unified(&text))
}

/// Le diff brut de la branche d'une tâche, tel qu'un relecteur le lit.
pub fn task_diff_text(root: &Path, task: TaskId) -> Result<String, String> {
    let branch = task_branch(task);
    if !branch_exists(root, &branch) {
        return Err(format!("la branche {branch} n’existe plus"));
    }
    // Trois points : depuis l'ancêtre commun, comme une revue de pull request.
    let range = format!("HEAD...{branch}");
    git_text(root, &["diff", "--no-color", "--no-ext-diff", "--find-renames", &range])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Fusionnée : le commit de fusion et la branche qui l'a reçue.
    Merged { commit: String, into: String },
    /// Conflit : la fusion a été annulée ; les fichiers en cause.
    Conflict { files: Vec<String>, into: String },
    /// La branche courante a des modifications non commitées.
    Dirty { into: String },
    /// Pas de branche courante (HEAD détachée).
    Detached,
    /// La branche de la tâche n'existe pas.
    Missing,
    Failed(String),
}

/// Fusionne la branche de la tâche dans la branche courante (`--no-ff`, pour
/// garder la trace de la tâche dans l'historique).
pub fn merge_task(root: &Path, task: TaskId, title: &str) -> MergeOutcome {
    let branch = task_branch(task);
    if !branch_exists(root, &branch) {
        return MergeOutcome::Missing;
    }
    let Some(into) = current_branch(root) else { return MergeOutcome::Detached };
    match git_text(root, &["status", "--porcelain", "--untracked-files=no"]) {
        Ok(status) if !status.trim().is_empty() => return MergeOutcome::Dirty { into },
        Ok(_) => {}
        Err(e) => return MergeOutcome::Failed(e),
    }
    let message = format!("Fusionne {task} : {title}");
    let merged = git(root, &["merge", "--no-ff", "--no-edit", "-m", &message, &branch]);
    match merged {
        Ok(out) if out.status.success() => {
            let commit = git_text(root, &["rev-parse", "--short", "HEAD"]).unwrap_or_default().trim().to_owned();
            MergeOutcome::Merged { commit, into }
        }
        Ok(out) => {
            let files: Vec<String> = git_text(root, &["diff", "--name-only", "--diff-filter=U"])
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .filter(|l| !l.is_empty())
                .collect();
            // Ne jamais laisser le projet au milieu d'une fusion.
            let _ = git(root, &["merge", "--abort"]);
            if files.is_empty() {
                MergeOutcome::Failed(String::from_utf8_lossy(&out.stderr).trim().to_owned())
            } else {
                MergeOutcome::Conflict { files, into }
            }
        }
        Err(e) => MergeOutcome::Failed(e.to_string()),
    }
}

/// Les fichiers qu'une fusion a apportés à la branche qui l'a reçue.
pub fn merge_changed_files(root: &Path, commit: &str) -> Result<Vec<String>, String> {
    let parent = format!("{commit}^1");
    git_text(root, &["diff", "--name-only", "--no-renames", &parent, commit]).map(|t| t.lines().map(str::to_owned).collect())
}

/// Annule une fusion sur la branche courante (`git revert -m 1`), avec ce
/// message ; renvoie le commit d'annulation. Ne touche à rien si la branche
/// courante a des modifications non commitées ou si l'annulation coince.
pub fn revert_merge(root: &Path, commit: &str, message: &str) -> Result<String, String> {
    match git_text(root, &["status", "--porcelain", "--untracked-files=no"]) {
        Ok(status) if !status.trim().is_empty() => return Err("la branche courante a des modifications non commitées".into()),
        Ok(_) => {}
        Err(e) => return Err(e),
    }
    if let Err(e) = git_text(root, &["revert", "-m", "1", "--no-commit", commit]) {
        let _ = git(root, &["revert", "--abort"]);
        return Err(e);
    }
    if let Err(e) = git_text(root, &["commit", "-q", "-m", message]) {
        let _ = git(root, &["revert", "--abort"]);
        return Err(e);
    }
    git_text(root, &["rev-parse", "--short", "HEAD"]).map(|s| s.trim().to_owned())
}

/// Après la fusion : retire le worktree et la branche de la tâche.
pub fn cleanup_task(root: &Path, task: TaskId) {
    let dir = worktree_dir(root, task);
    if dir.exists() {
        let _ = git(root, &["worktree", "remove", "--force", &dir.display().to_string()]);
    }
    // `-d` : seulement si elle est bien fusionnée.
    let _ = git(root, &["branch", "-d", &task_branch(task)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un dépôt jetable avec un premier commit sur `main`.
    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zyvro-git-{name}-{}", crate::engine::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "zyvro"]);
        run(&["config", "user.email", "zyvro@localhost"]);
        run(&["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("README.md"), "# Projet\n\nUne ligne.\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "Premier commit"]);
        dir
    }

    fn commit_on_branch(dir: &Path, branch: &str, file: &str, content: &str) {
        let run = |args: &[&str]| assert!(git(dir, args).unwrap().status.success(), "git {args:?}");
        run(&["checkout", "-q", "-b", branch]);
        std::fs::write(dir.join(file), content).unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "Travail de la tâche"]);
        run(&["checkout", "-q", "main"]);
    }

    #[test]
    fn a_merge_can_be_reverted_and_the_branch_restored() {
        let dir = repo("revert");
        commit_on_branch(&dir, "zyvro/T-3", "HELLO.md", "Bienvenue !\n");
        let MergeOutcome::Merged { commit, .. } = merge_task(&dir, TaskId(3), "Ajouter HELLO.md") else { panic!("fusion attendue") };
        assert_eq!(merge_changed_files(&dir, &commit).unwrap(), vec!["HELLO.md".to_owned()]);

        let revert = revert_merge(&dir, &commit, "Annule la fusion de T-3").unwrap();
        assert!(!dir.join("HELLO.md").exists());
        assert_eq!(git_text(&dir, &["log", "-1", "--format=%s"]).unwrap().trim(), "Annule la fusion de T-3");
        assert!(branch_exists(&dir, "zyvro/T-3"), "la branche reste, pour reprendre le travail");

        // La recette donnée à la session : intégrer main, annuler l'annulation.
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        run(&["checkout", "-q", "zyvro/T-3"]);
        run(&["merge", "-q", "--no-edit", "main"]);
        assert!(!dir.join("HELLO.md").exists(), "main apporte l'annulation");
        run(&["revert", "--no-edit", &revert]);
        assert!(dir.join("HELLO.md").exists(), "le travail est rétabli sur la branche");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn diff_then_merge_then_cleanup() {
        let dir = repo("merge");
        commit_on_branch(&dir, "zyvro/T-1", "HELLO.md", "Bienvenue !\n");

        let diff = task_diff(&dir, TaskId(1)).unwrap();
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].path, "HELLO.md");
        assert!(diff[0].created);

        match merge_task(&dir, TaskId(1), "Ajouter HELLO.md") {
            MergeOutcome::Merged { into, commit } => {
                assert_eq!(into, "main");
                assert!(!commit.is_empty());
            }
            other => panic!("fusion attendue, obtenu {other:?}"),
        }
        assert!(dir.join("HELLO.md").exists());
        let log = git_text(&dir, &["log", "-1", "--format=%s"]).unwrap();
        assert_eq!(log.trim(), "Fusionne T-1 : Ajouter HELLO.md");

        cleanup_task(&dir, TaskId(1));
        assert!(!branch_exists(&dir, "zyvro/T-1"));
        assert!(task_diff(&dir, TaskId(1)).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_conflict_is_reported_and_leaves_the_project_untouched() {
        let dir = repo("conflict");
        commit_on_branch(&dir, "zyvro/T-2", "README.md", "# Projet\n\nVersion de la tâche.\n");
        std::fs::write(dir.join("README.md"), "# Projet\n\nVersion de main.\n").unwrap();
        assert!(git(&dir, &["commit", "-qam", "Changement sur main"]).unwrap().status.success());

        match merge_task(&dir, TaskId(2), "Réécrire le README") {
            MergeOutcome::Conflict { files, into } => {
                assert_eq!(files, vec!["README.md".to_owned()]);
                assert_eq!(into, "main");
            }
            other => panic!("conflit attendu, obtenu {other:?}"),
        }
        // Fusion annulée : rien en cours, main intact.
        assert!(!dir.join(".git").join("MERGE_HEAD").exists());
        assert_eq!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "# Projet\n\nVersion de main.\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn uncommitted_changes_block_the_merge() {
        let dir = repo("dirty");
        commit_on_branch(&dir, "zyvro/T-3", "A.md", "a\n");
        std::fs::write(dir.join("README.md"), "modifié sans commit\n").unwrap();
        assert_eq!(merge_task(&dir, TaskId(3), "A"), MergeOutcome::Dirty { into: "main".into() });
        assert_eq!(merge_task(&dir, TaskId(9), "absente"), MergeOutcome::Missing);
        std::fs::remove_dir_all(dir).ok();
    }
}
