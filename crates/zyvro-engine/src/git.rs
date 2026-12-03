//! Git, côté moteur : le diff d'une tâche, sa fusion, le nettoyage.
//!
//! Chaque tâche travaille sur sa branche `zyvro/T-n`, dans un **emplacement**
//! de travail : un worktree gardé d'une tâche à l'autre
//! (`.zyvro/worktrees/slot-1`…), avec ce que Git ignore (`target/`,
//! `node_modules/`). Une nouvelle tâche s'y installe sur la branche principale à
//! jour et ne recompile que ce qui a changé ; le chemin ne change pas, ce que
//! Cargo exige pour réutiliser ses builds incrémentaux. La tâche garde son
//! emplacement jusqu'à sa fusion (sa session y reprend sa conversation).
//!
//! Les tâches sont fusionnées et vérifiées sur la **branche d'Atlas Editor**
//! (`zyvro/integration`), dans son propre dossier (`.zyvro/worktrees/integration`,
//! avec son `target/`) : le dossier du projet, celui de l'humain, n'est jamais
//! touché pendant ce temps. Sa branche courante suit ensuite par avance rapide,
//! quand il n'y a pas de modifications non commitées ([`follow`]) ; ce qu'il
//! commite de son côté est intégré à la branche d'Atlas Editor avant ([`integration`]).
//! Les nouvelles tâches partent de la branche d'Atlas Editor : elles voient le travail
//! déjà fusionné, même si la branche de l'humain ne l'a pas encore.
//!
//! La revue montre le diff de la branche d'une tâche depuis son point de départ ;
//! une fusion qui coince s'annule entièrement.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use zyvro_core::diff::{FileDiff, parse_unified};
use zyvro_core::ids::TaskId;

use crate::engine::DATA_DIR;

pub fn task_branch(task: TaskId) -> String {
    format!("zyvro/{task}")
}

/// L'ancien worktree d'une tâche (`.zyvro/worktrees/T-n`), d'avant les emplacements.
pub fn worktree_dir(root: &Path, task: TaskId) -> PathBuf {
    root.join(DATA_DIR).join("worktrees").join(task.to_string())
}

const SLOT_PREFIX: &str = "slot-";

/// La branche d'Atlas Editor, où les tâches sont fusionnées et vérifiées.
pub const INTEGRATION: &str = "zyvro/integration";

/// Le dossier de la branche d'Atlas Editor.
pub fn integration_dir(root: &Path) -> PathBuf {
    root.join(DATA_DIR).join("worktrees").join("integration")
}

/// D'où partent les tâches et leurs diffs : la branche d'Atlas Editor si elle existe,
/// sinon la branche courante du projet.
pub fn base_ref(root: &Path) -> &'static str {
    if branch_exists(root, INTEGRATION) { INTEGRATION } else { "HEAD" }
}

fn is_ancestor(dir: &Path, ancestor: &str, of: &str) -> bool {
    git(dir, &["merge-base", "--is-ancestor", ancestor, of]).is_ok_and(|o| o.status.success())
}

fn conflicted(dir: &Path) -> Vec<String> {
    git_text(dir, &["diff", "--name-only", "--diff-filter=U"])
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .filter(|l| !l.is_empty())
        .collect()
}

/// Prépare la branche d'Atlas Editor et son dossier (créés depuis la branche courante
/// du projet), et y intègre ce que l'humain a commité de son côté depuis.
/// Renvoie son dossier.
pub fn integration(root: &Path) -> Result<PathBuf, String> {
    let dir = integration_dir(root);
    if !is_worktree(&dir) {
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{} : {e}", dir.display()))?;
        }
        let _ = git(root, &["worktree", "prune"]);
        let path = dir.display().to_string();
        if branch_exists(root, INTEGRATION) {
            git_text(root, &["worktree", "add", &path, INTEGRATION])?;
        } else {
            git_text(root, &["worktree", "add", "-b", INTEGRATION, &path, "HEAD"])?;
        }
    }
    // Le dossier d'Atlas Editor n'a jamais rien en cours : un reste d'opération interrompue part.
    if is_dirty(&dir) {
        git_text(&dir, &["reset", "--hard", "--quiet"])?;
    }
    if let Some(user) = current_branch(root).filter(|b| b != INTEGRATION && !b.starts_with("zyvro/"))
        && !is_ancestor(&dir, &user, "HEAD")
    {
        if is_ancestor(&dir, "HEAD", &user) {
            git_text(&dir, &["merge", "--ff-only", "--quiet", &user])?;
        } else {
            let message = format!("Intègre {user}");
            if let Err(e) = git_text(&dir, &["merge", "--no-edit", "-m", &message, &user]) {
                let files = conflicted(&dir);
                let _ = git(&dir, &["merge", "--abort"]);
                return Err(if files.is_empty() {
                    e
                } else {
                    format!("ta branche {user} et celle d’Atlas Editor modifient les mêmes lignes ({})", files.join(", "))
                });
            }
        }
    }
    Ok(dir)
}

/// Où en est la branche courante du projet par rapport à celle d'Atlas Editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Follow {
    /// Elle a tout le travail d'Atlas Editor.
    UpToDate,
    /// Elle vient d'avancer de ce nombre de commits.
    Advanced(u32),
    /// Ce nombre de commits attendent : le dossier a des modifications non commitées.
    Dirty(u32),
    /// L'humain a commité de son côté : Atlas Editor intègre son travail d'abord.
    Diverged(u32),
    /// Le dossier n'est sur aucune branche.
    Detached,
    Failed(String),
}

/// Combien de commits la branche d'Atlas Editor a d'avance sur la branche courante.
pub fn ahead(root: &Path) -> u32 {
    let Some(user) = current_branch(root) else { return 0 };
    if !branch_exists(root, INTEGRATION) {
        return 0;
    }
    git_text(root, &["rev-list", "--count", &format!("{user}..{INTEGRATION}")]).ok().and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

/// Fait suivre la branche d'Atlas Editor à la branche courante du projet, par avance
/// rapide, si le dossier n'a pas de modifications non commitées. Ne touche à
/// rien sinon.
pub fn follow(root: &Path) -> Follow {
    if !branch_exists(root, INTEGRATION) {
        return Follow::UpToDate;
    }
    let Some(user) = current_branch(root) else { return Follow::Detached };
    if user.starts_with("zyvro/") {
        return Follow::Detached;
    }
    let n = ahead(root);
    if n == 0 {
        return Follow::UpToDate;
    }
    if !is_ancestor(root, &user, INTEGRATION) {
        return Follow::Diverged(n);
    }
    if is_dirty(root) {
        return Follow::Dirty(n);
    }
    match git_text(root, &["merge", "--ff-only", "--quiet", INTEGRATION]) {
        Ok(_) => Follow::Advanced(n),
        Err(e) => Follow::Failed(e),
    }
}

/// Le dépôt distant que suit la branche courante du projet : `origin` et `main`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    pub branch: String,
    /// Son adresse (`https://github.com/o/r.git`).
    pub url: String,
}

impl Upstream {
    /// Un dépôt GitHub, dont la CI se lit avec le GitHub CLI.
    pub fn on_github(&self) -> bool {
        self.url.contains("github.com")
    }
}

/// L'amont de la branche courante du projet, s'il en a un (`git push -u` ou un clone).
pub fn upstream(root: &Path) -> Option<Upstream> {
    let branch = current_branch(root).filter(|b| !b.starts_with("zyvro/"))?;
    let config = |key: String| git_text(root, &["config", "--get", &key]).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let remote = config(format!("branch.{branch}.remote")).filter(|r| r != ".")?;
    let merge = config(format!("branch.{branch}.merge"))?;
    let url = config(format!("remote.{remote}.url"))?;
    Some(Upstream { remote, branch: merge.trim_start_matches("refs/heads/").to_owned(), url })
}

/// Pousse la branche d'Atlas Editor vers l'amont du projet. Ce que l'amont a reçu
/// d'ailleurs (une PR fusionnée sur GitHub, un push d'une autre machine) est
/// intégré d'abord ; s'il modifie les mêmes lignes, rien ne part. Rend le
/// commit poussé, en entier.
pub fn publish(root: &Path, up: &Upstream) -> Result<String, String> {
    let dir = integration(root)?;
    git_text(&dir, &["fetch", "--quiet", &up.remote, &up.branch])?;
    let theirs = format!("refs/remotes/{}/{}", up.remote, up.branch);
    let known = git_text(&dir, &["rev-parse", "--verify", "--quiet", &theirs]).is_ok();
    if known && !is_ancestor(&dir, &theirs, "HEAD") {
        if is_ancestor(&dir, "HEAD", &theirs) {
            git_text(&dir, &["merge", "--ff-only", "--quiet", &theirs])?;
        } else {
            let message = format!("Intègre {}/{}", up.remote, up.branch);
            if let Err(e) = git_text(&dir, &["merge", "--no-edit", "-m", &message, &theirs]) {
                let files = conflicted(&dir);
                let _ = git(&dir, &["merge", "--abort"]);
                return Err(if files.is_empty() {
                    e
                } else {
                    format!("{}/{} et la branche d’Atlas Editor modifient les mêmes lignes ({})", up.remote, up.branch, files.join(", "))
                });
            }
        }
    }
    git_text(&dir, &["push", "--quiet", &up.remote, &format!("HEAD:refs/heads/{}", up.branch)])?;
    git_text(&dir, &["rev-parse", "HEAD"]).map(|s| s.trim().to_owned())
}

/// L'emplacement de travail n° `n`.
pub fn slot_dir(root: &Path, n: usize) -> PathBuf {
    root.join(DATA_DIR).join("worktrees").join(format!("{SLOT_PREFIX}{n}"))
}

/// Les emplacements qui existent, dans l'ordre, et la tâche dont chacun porte
/// la branche (aucune s'il est détaché).
pub fn slots(root: &Path) -> Vec<(usize, PathBuf, Option<TaskId>)> {
    let Ok(text) = git_text(root, &["worktree", "list", "--porcelain"]) else { return Vec::new() };
    let mut found = Vec::new();
    for block in text.split("\n\n") {
        let path = block.lines().find_map(|l| l.strip_prefix("worktree ")).map(PathBuf::from);
        let branch = block.lines().find_map(|l| l.strip_prefix("branch refs/heads/"));
        let Some(path) = path else { continue };
        let in_zyvro = path.parent().and_then(|p| p.file_name()).is_some_and(|f| f == "worktrees");
        let number = path.file_name().and_then(|f| f.to_str()).and_then(|f| f.strip_prefix(SLOT_PREFIX)).and_then(|n| n.parse().ok());
        let Some(n) = number.filter(|_| in_zyvro) else { continue };
        let task = branch.and_then(|b| b.strip_prefix("zyvro/")).and_then(|t| t.parse().ok());
        found.push((n, slot_dir(root, n), task));
    }
    found.sort_by_key(|(n, ..)| *n);
    found
}

/// Où travaille une tâche : son ancien worktree, ou l'emplacement qui porte sa branche.
pub fn task_dir(root: &Path, task: TaskId) -> Option<PathBuf> {
    let legacy = worktree_dir(root, task);
    if legacy.join(".git").exists() {
        return Some(legacy);
    }
    slots(root).into_iter().find(|(_, _, t)| *t == Some(task)).map(|(_, dir, _)| dir).filter(|dir| is_worktree(dir))
}

/// Le dossier d'un worktree d'Atlas Editor (`.zyvro/worktrees/…`) : ce au-dessus de
/// quoi Git ne doit jamais chercher de dépôt pour lui. Sans cette limite, un
/// emplacement vide ou effacé à moitié laisserait Git remonter jusqu'au dépôt
/// du projet et y appliquer `reset --hard`, `clean`, `switch`… sur le dossier
/// de l'humain.
pub fn ceiling(dir: &Path) -> Option<PathBuf> {
    let parent = dir.parent()?;
    (parent.file_name()? == "worktrees" && parent.parent()?.file_name()? == DATA_DIR).then(|| parent.to_path_buf())
}

/// `dir` est bien la racine d'un worktree en état de marche (pas un dossier
/// vide, ni un worktree dont Git a perdu la trace).
pub fn is_worktree(dir: &Path) -> bool {
    if !dir.join(".git").exists() {
        return false;
    }
    let Ok(top) = git_text(dir, &["rev-parse", "--show-toplevel"]) else { return false };
    match (std::fs::canonicalize(top.trim()), std::fs::canonicalize(dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Installe une tâche dans un emplacement : le sien si elle en a déjà un, sinon
/// le premier libre parmi `count` (jamais créé, détaché, ou qui porte une tâche
/// qui n'est plus en vie : fusionnée, abandonnée). L'emplacement est remis
/// propre — fichiers suivis et non suivis — mais garde ce que Git ignore.
/// `Ok(None)` : tous les emplacements sont pris.
pub fn take_slot(root: &Path, task: TaskId, count: usize, alive: &dyn Fn(TaskId) -> bool) -> Result<Option<PathBuf>, String> {
    // Deux sessions qui démarrent ensemble verraient le même emplacement libre
    // et s'y installeraient toutes les deux (« index.lock: File exists ») : un
    // emplacement se choisit et se prépare un à la fois.
    static CHOOSING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = CHOOSING.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(dir) = task_dir(root, task) {
        return Ok(Some(dir));
    }
    let taken = slots(root);
    let free = (1..=count.max(1)).find(|n| match taken.iter().find(|(m, ..)| m == n) {
        None => true,
        Some((_, _, holder)) => holder.is_none_or(|t| !alive(t)),
    });
    let Some(n) = free else { return Ok(None) };
    let dir = slot_dir(root, n);
    let base = git_text(root, &["rev-parse", base_ref(root)])?.trim().to_owned();
    let branch = task_branch(task);
    // Un emplacement que Git connaît encore mais dont le dossier a disparu, est
    // vide ou ne porte plus son worktree (`.zyvro/` effacé à la main) : on le
    // recrée. Jamais de commande Git dedans avant : elle remonterait au projet.
    if !taken.iter().any(|(m, ..)| *m == n) || !is_worktree(&dir) {
        // Un dossier resté là sans être un worktree : Git ne peut pas l'occuper.
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{} : {e}", dir.display()))?;
        }
        let _ = git(root, &["worktree", "prune"]);
        let path = dir.display().to_string();
        if branch_exists(root, &branch) {
            git_text(root, &["worktree", "add", &path, &branch])?;
        } else {
            git_text(root, &["worktree", "add", "-b", &branch, &path, &base])?;
        }
        return Ok(Some(dir));
    }
    // Ce que la tâche précédente a laissé part ; ce que Git ignore reste.
    git_text(&dir, &["reset", "--hard", "--quiet"])?;
    git_text(&dir, &["clean", "-fdq"])?;
    if branch_exists(root, &branch) {
        git_text(&dir, &["switch", "--quiet", &branch])?;
    } else {
        git_text(&dir, &["switch", "--quiet", "-c", &branch, &base])?;
    }
    Ok(Some(dir))
}

fn git(root: &Path, args: &[&str]) -> std::io::Result<Output> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(root).args(args).stdin(Stdio::null());
    if let Some(limit) = ceiling(root) {
        cmd.env("GIT_CEILING_DIRECTORIES", limit);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console.
        cmd.creation_flags(0x0800_0000);
    }
    // Seules les commandes qui créent un commit ont besoin d'une identité.
    let commits = args.first().is_some_and(|c| matches!(*c, "merge" | "revert" | "commit" | "cherry-pick"));
    if commits && let Some((name, email)) = commit_identity(root) {
        for (key, value) in identity_env(&name, &email) {
            cmd.env(key, value);
        }
    }
    // Le réseau : jamais d'invite, ni dans un terminal qu'il n'y a pas, ni en
    // fenêtre ; sans accès enregistré, la commande échoue et le dit.
    if args.first().is_some_and(|c| matches!(*c, "fetch" | "push" | "ls-remote")) {
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never");
    }
    cmd.output()
}

/// Fait d'un dossier qui n'est pas encore sous Git un dépôt, sur `main`,
/// avec un premier commit de tout ce que son `.gitignore` n'exclut pas (le
/// dossier `.zyvro/` est exclu localement). Rend le commit créé.
pub fn init_repo(root: &Path) -> Result<String, String> {
    if root.join(".git").exists() {
        return Err("ce dossier est déjà un dépôt Git".to_owned());
    }
    git_text(root, &["init", "-b", "main"])?;
    let exclude = root.join(".git").join("info").join("exclude");
    let current = std::fs::read_to_string(&exclude).unwrap_or_default();
    if !current.lines().any(|l| matches!(l.trim(), "/.zyvro/" | ".zyvro/")) {
        if let Some(dir) = exclude.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let sep = if current.is_empty() || current.ends_with('\n') { "" } else { "\n" };
        std::fs::write(&exclude, format!("{current}{sep}/.zyvro/\n")).map_err(|e| e.to_string())?;
    }
    git_text(root, &["add", "-A"])?;
    git_text(root, &["commit", "--allow-empty", "-q", "-m", "Premier commit"])?;
    git_text(root, &["rev-parse", "--short", "HEAD"]).map(|s| s.trim().to_owned())
}

/// Un nom et une adresse pour les commits ; `None` : Git en a déjà une.
type Identity = Option<(String, String)>;

/// Les variables qui donnent une identité aux commits d'un processus Git.
pub fn identity_env(name: &str, email: &str) -> [(&'static str, String); 4] {
    [
        ("GIT_AUTHOR_NAME", name.to_owned()),
        ("GIT_AUTHOR_EMAIL", email.to_owned()),
        ("GIT_COMMITTER_NAME", name.to_owned()),
        ("GIT_COMMITTER_EMAIL", email.to_owned()),
    ]
}

/// L'identité à donner aux commits d'Atlas Editor et de ses sessions dans ce dépôt,
/// quand Git n'en a aucune (ni `user.name` ni `user.email`, ni variables
/// d'environnement) : celle du dernier commit du projet, sinon « Atlas Editor ». Sans
/// elle, une fusion ou une annulation échouerait selon la façon dont Atlas Editor a
/// été lancé. `None` : Git en a déjà une. Relevée à chaque commit (rares).
pub fn commit_identity(dir: &Path) -> Identity {
    let raw = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).args(args).stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output().ok()
    };
    if ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"].iter().all(|v| raw(&["var", v]).is_some_and(|o| o.status.success())) {
        return None;
    }
    let last = raw(&["log", "-1", "--format=%an%x00%ae"]).filter(|o| o.status.success()).and_then(|o| {
        let text = String::from_utf8_lossy(&o.stdout).trim().to_owned();
        let (name, email) = text.split_once('\0')?;
        (!name.is_empty() && !email.is_empty()).then(|| (name.to_owned(), email.to_owned()))
    });
    Some(last.unwrap_or_else(|| ("Atlas Editor".to_owned(), "zyvro@localhost".to_owned())))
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
    let range = format!("{}...{}", base_ref(root), task_branch(task));
    git_text(root, &["diff", "--name-only", "--no-renames", &range]).map(|t| t.lines().map(str::to_owned).collect())
}

/// Combien de commits la branche d'une tâche a depuis son point de départ ;
/// `None` si Git ne sait pas le dire (branche absente…).
pub fn task_commits(root: &Path, task: TaskId) -> Option<u32> {
    let range = format!("{}..{}", base_ref(root), task_branch(task));
    git_text(root, &["rev-list", "--count", &range]).ok().and_then(|n| n.trim().parse().ok())
}

/// Le dernier commit de la branche d'une tâche.
pub fn branch_head(root: &Path, task: TaskId) -> Option<String> {
    git_text(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", task_branch(task))]).ok().map(|s| s.trim().to_owned())
}

/// Ce que l'état du dossier ne regarde jamais : le dossier d'Atlas Editor, même si
/// le projet l'a commité (son journal change sans cesse).
const NOT_THE_PROJECT: &str = ":(exclude).zyvro";

/// Des fichiers suivis par Git ont des modifications non commitées. Les
/// fichiers non suivis (artefacts de build…) et `.zyvro/` ne comptent pas.
pub fn is_dirty(dir: &Path) -> bool {
    git_text(dir, &["status", "--porcelain", "--untracked-files=no", "--", ".", NOT_THE_PROJECT]).map_or(true, |s| !s.trim().is_empty())
}

/// Le projet a commité le dossier d'Atlas Editor (un `git add -A` avant qu'Atlas Editor
/// ne l'exclue) : son journal se retrouve dans l'historique et dans chaque
/// emplacement de travail.
pub fn tracks_data_dir(root: &Path) -> bool {
    git_text(root, &["ls-files", "--", DATA_DIR]).is_ok_and(|s| !s.trim().is_empty())
}

/// Retire `.zyvro/` du suivi de Git, sur la branche du projet, en un commit ;
/// les fichiers restent sur le disque. Refusé si l'humain a déjà indexé
/// autre chose : ce commit ne doit emporter que ça. Rend le commit.
pub fn untrack_data_dir(root: &Path) -> Result<String, String> {
    if !git(root, &["diff", "--cached", "--quiet"]).is_ok_and(|o| o.status.success()) {
        return Err("des changements sont déjà indexés dans ton dossier : commite-les ou retire-les de l’index, puis réessaie".to_owned());
    }
    git_text(root, &["rm", "-r", "-q", "--cached", "--", DATA_DIR])?;
    let message = "Retire .zyvro du suivi Git (le journal d’Atlas Editor reste local)";
    if let Err(e) = git_text(root, &["commit", "-q", "-m", message]) {
        // Rien ne reste à moitié fait : les fichiers redeviennent suivis.
        let _ = git(root, &["reset", "-q", "--", DATA_DIR]);
        return Err(e);
    }
    git_text(root, &["rev-parse", "--short", "HEAD"]).map(|s| s.trim().to_owned())
}

/// Le travail d'une session n'est pas tout commité : fichiers suivis modifiés,
/// ou nouveaux fichiers que Git ne suit pas et n'ignore pas (un test écrit et
/// jamais ajouté). Ce que `.gitignore` écarte (target/…) ne compte pas.
pub fn has_uncommitted_work(dir: &Path) -> bool {
    git_text(dir, &["status", "--porcelain", "--", ".", NOT_THE_PROJECT]).map_or(true, |s| !s.trim().is_empty())
}

/// La branche courante du projet, si elle en a une (pas de HEAD détachée).
pub fn current_branch(root: &Path) -> Option<String> {
    git_text(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().map(|s| s.trim().to_owned())
}

/// Le diff de la branche de la tâche depuis son point de départ.
pub fn task_diff(root: &Path, task: TaskId) -> Result<Vec<FileDiff>, String> {
    task_diff_text(root, task).map(|text| parse_unified(&text))
}

/// Ce que la dernière fusion de la tâche a apporté (sa branche, une fois
/// supprimée) : le diff de son commit « Fusionne T-n » sur la branche d'Atlas Editor,
/// par rapport à son premier parent. Avec ce commit.
pub fn merged_task_diff(root: &Path, task: TaskId) -> Result<(String, Vec<FileDiff>), String> {
    let grep = format!("--grep=Fusionne {task} :");
    let sha = git_text(root, &["log", base_ref(root), "--merges", "-F", &grep, "-1", "--format=%H"])?.trim().to_owned();
    if sha.is_empty() {
        return Err(format!("aucune fusion de {task} sur la branche d’Atlas Editor"));
    }
    let text = git_text(root, &["diff", "--no-color", "--no-ext-diff", "--find-renames", &format!("{sha}^1"), &sha])?;
    Ok((sha, parse_unified(&text)))
}

/// Le diff brut de la branche d'une tâche, tel qu'un relecteur le lit.
pub fn task_diff_text(root: &Path, task: TaskId) -> Result<String, String> {
    let branch = task_branch(task);
    if !branch_exists(root, &branch) {
        return Err(format!("la branche {branch} n’existe plus"));
    }
    // Trois points : depuis l'ancêtre commun, comme une revue de pull request.
    let range = format!("{}...{branch}", base_ref(root));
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

/// Fusionne la branche de la tâche dans la branche d'Atlas Editor (`--no-ff`, pour
/// garder la trace de la tâche dans l'historique), dans son dossier : celui du
/// projet n'est pas touché.
pub fn merge_task(root: &Path, task: TaskId, title: &str) -> MergeOutcome {
    let branch = task_branch(task);
    if !branch_exists(root, &branch) {
        return MergeOutcome::Missing;
    }
    let dir = match integration(root) {
        Ok(dir) => dir,
        Err(e) => return MergeOutcome::Failed(e),
    };
    let into = INTEGRATION.to_owned();
    let message = format!("Fusionne {task} : {title}");
    let merged = git(&dir, &["merge", "--no-ff", "--no-edit", "-m", &message, &branch]);
    match merged {
        Ok(out) if out.status.success() => {
            let commit = git_text(&dir, &["rev-parse", "--short", "HEAD"]).unwrap_or_default().trim().to_owned();
            MergeOutcome::Merged { commit, into }
        }
        Ok(out) => {
            let files = conflicted(&dir);
            // Ne jamais laisser la branche d'Atlas Editor au milieu d'une fusion.
            let _ = git(&dir, &["merge", "--abort"]);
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
    let dir = integration_dir(root);
    let root = dir.as_path();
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

/// Les fusions encore en vigueur de ces tâches dans la branche courante, de la
/// plus récente à la plus ancienne, avec leur tâche. Une fusion déjà défaite
/// par une annulation (« Annule la fusion de T-n ») ne compte plus : la tâche
/// a été refusionnée depuis avec la recette, et c'est cette nouvelle fusion
/// qui porte tout son travail.
pub fn live_merges(root: &Path, tasks: &[TaskId]) -> Result<Vec<(String, TaskId)>, String> {
    if tasks.is_empty() {
        return Ok(Vec::new());
    }
    let mut args: Vec<String> = vec!["log".into(), base_ref(root).into(), "--format=%H%x09%s".into(), "-F".into()];
    for task in tasks {
        args.push(format!("--grep=Fusionne {task} :"));
        args.push(format!("--grep=Annule la fusion de {task} "));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let log = git_text(root, &args)?;
    let task_after = |subject: &str, prefix: &str| -> Option<TaskId> {
        subject.strip_prefix(prefix)?.split([' ', ':']).next()?.parse().ok()
    };
    let mut undone = std::collections::HashSet::new();
    let mut merges = Vec::new();
    for line in log.lines() {
        let Some((sha, subject)) = line.split_once('\t') else { continue };
        if let Some(task) = task_after(subject, "Annule la fusion de ").filter(|t| tasks.contains(t)) {
            undone.insert(task);
        } else if let Some(task) = task_after(subject, "Fusionne ").filter(|t| tasks.contains(t))
            && !undone.contains(&task)
        {
            merges.push((sha.to_owned(), task));
        }
    }
    Ok(merges)
}

/// Les fusions de tâches que la branche d'Atlas Editor porterait sur celle du projet
/// sans qu'une vérification après fusion les ait couvertes : ni dans la
/// branche du projet, ni avant `checked` (le dernier commit vérifié, réussi ou
/// non). La plus récente d'abord. Une vérification interrompue (Atlas Editor fermé
/// pendant qu'elle tournait) laisse sa fusion ici.
pub fn unchecked_merges(root: &Path, checked: Option<&str>) -> Vec<(String, TaskId)> {
    if !branch_exists(root, INTEGRATION) {
        return Vec::new();
    }
    let Some(user) = current_branch(root).filter(|b| !b.starts_with("zyvro/")) else { return Vec::new() };
    let mut args = vec!["log".to_owned(), "--merges".into(), "--format=%H%x09%s".into(), "-F".into(), "--grep=Fusionne T-".into(), INTEGRATION.into()];
    args.push(format!("^{user}"));
    // Un commit disparu (historique réécrit) ne couvre plus rien.
    if let Some(c) = checked.filter(|c| git(root, &["rev-parse", "--verify", "--quiet", &format!("{c}^{{commit}}")]).is_ok_and(|o| o.status.success())) {
        args.push(format!("^{c}"));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    git_text(root, &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (sha, subject) = line.split_once('\t')?;
            let task = subject.strip_prefix("Fusionne ")?.split([' ', ':']).next()?.parse().ok()?;
            Some((sha.to_owned(), task))
        })
        .collect()
}

/// Annule ces fusions (les plus récentes d'abord) en un seul commit, avec ce
/// message ; renvoie ce commit. Ne touche à rien si la branche courante a des
/// modifications non commitées ou si une annulation coince.
pub fn revert_merges(root: &Path, merges: &[String], message: &str) -> Result<String, String> {
    let dir = integration(root)?;
    let root = dir.as_path();
    match git_text(root, &["status", "--porcelain", "--untracked-files=no"]) {
        Ok(status) if !status.trim().is_empty() => return Err("la branche courante a des modifications non commitées".into()),
        Ok(_) => {}
        Err(e) => return Err(e),
    }
    let mut args = vec!["revert", "-m", "1", "--no-commit"];
    args.extend(merges.iter().map(String::as_str));
    if let Err(e) = git_text(root, &args) {
        let _ = git(root, &["revert", "--abort"]);
        let _ = git(root, &["reset", "--hard", "--quiet", "HEAD"]);
        return Err(e);
    }
    if let Err(e) = git_text(root, &["commit", "-q", "-m", message]) {
        let _ = git(root, &["revert", "--abort"]);
        let _ = git(root, &["reset", "--hard", "--quiet", "HEAD"]);
        return Err(e);
    }
    git_text(root, &["rev-parse", "--short", "HEAD"]).map(|s| s.trim().to_owned())
}

/// Après la fusion : l'emplacement lâche la branche de la tâche (il garde ses
/// builds pour la suivante), puis la branche est supprimée. Un ancien worktree
/// de tâche est retiré.
pub fn cleanup_task(root: &Path, task: TaskId) {
    let dir = worktree_dir(root, task);
    if dir.exists() {
        let _ = git(root, &["worktree", "remove", "--force", &dir.display().to_string()]);
    } else if let Some((_, slot, _)) = slots(root).into_iter().find(|(_, _, t)| *t == Some(task)) {
        let _ = git(&slot, &["switch", "--detach", "--quiet"]);
    }
    // `-d` : seulement si elle est bien fusionnée — dans la branche d'Atlas Editor.
    let integration = integration_dir(root);
    let at = if integration.join(".git").exists() { integration } else { root.to_path_buf() };
    let _ = git(&at, &["branch", "-d", &task_branch(task)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_repo_commits_what_gitignore_keeps() {
        let dir = std::env::temp_dir().join(format!("zyvro-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".zyvro")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src").join("index.js"), "1").unwrap();
        std::fs::write(dir.join(".env"), "SECRET=1").unwrap();
        std::fs::write(dir.join(".gitignore"), ".env\n").unwrap();
        std::fs::write(dir.join(".zyvro").join("events.jsonl"), "{}").unwrap();
        let commit = init_repo(&dir).expect("init");
        assert!(!commit.is_empty());
        let files = git_text(&dir, &["ls-files"]).unwrap();
        assert!(files.lines().any(|l| l == "src/index.js"), "{files}");
        assert!(!files.lines().any(|l| l == ".env"), "{files}");
        assert!(!files.contains(".zyvro"), "{files}");
        assert_eq!(git_text(&dir, &["branch", "--show-current"]).unwrap().trim(), "main");
        assert!(init_repo(&dir).is_err(), "pas deux fois");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Un dépôt jetable avec un premier commit sur `main`.
    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zyvro-git-{name}-{}", crate::engine::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "zyvro"]);
        run(&["config", "user.email", "zyvro@localhost"]);
        run(&["config", "core.autocrlf", "false"]);
        // Comme Atlas Editor le fait à l'ouverture : son dossier n'entre pas dans les commits.
        std::fs::create_dir_all(dir.join(".git").join("info")).unwrap();
        std::fs::write(dir.join(".git").join("info").join("exclude"), "/.zyvro/\n").unwrap();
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
    fn a_slot_is_kept_from_one_task_to_the_next_with_its_builds() {
        let dir = repo("slots");
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        let run = |at: &Path, args: &[&str]| assert!(git(at, args).unwrap().status.success(), "git {args:?}");
        run(&dir, &["add", "."]);
        run(&dir, &["commit", "-q", "-m", "Ignorer target"]);
        std::fs::create_dir_all(dir.join(".git").join("info")).unwrap();
        std::fs::write(dir.join(".git").join("info").join("exclude"), "/.zyvro/\n").unwrap();
        let everyone = |_: TaskId| true;

        // Deux emplacements : deux tâches, puis plus de place.
        let one = take_slot(&dir, TaskId(1), 2, &everyone).unwrap().unwrap();
        let two = take_slot(&dir, TaskId(2), 2, &everyone).unwrap().unwrap();
        assert_eq!((one.clone(), two.clone()), (slot_dir(&dir, 1), slot_dir(&dir, 2)));
        assert_eq!(take_slot(&dir, TaskId(3), 2, &everyone).unwrap(), None, "tout est pris");
        assert_eq!(take_slot(&dir, TaskId(1), 2, &everyone).unwrap(), Some(one.clone()), "une tâche garde le sien");
        assert_eq!(task_dir(&dir, TaskId(2)), Some(two));

        // T-1 travaille, laisse un build et un brouillon, puis fusionne.
        std::fs::create_dir_all(one.join("target")).unwrap();
        std::fs::write(one.join("target").join("build.bin"), "chaud").unwrap();
        std::fs::write(one.join("A.md"), "a\n").unwrap();
        run(&one, &["add", "A.md"]);
        run(&one, &["commit", "-q", "-m", "Travail de T-1"]);
        std::fs::write(one.join("brouillon.txt"), "oublié").unwrap();
        assert!(matches!(merge_task(&dir, TaskId(1), "A"), MergeOutcome::Merged { .. }));
        cleanup_task(&dir, TaskId(1));
        assert!(!branch_exists(&dir, "zyvro/T-1"));
        assert_eq!(slots(&dir)[0], (1, one.clone(), None), "l’emplacement reste, détaché");

        // T-3 s'y installe : main à jour, le build est encore là, le brouillon non.
        assert_eq!(take_slot(&dir, TaskId(3), 2, &everyone).unwrap(), Some(one.clone()));
        assert!(one.join("A.md").exists(), "parti de la branche principale à jour");
        assert_eq!(std::fs::read_to_string(one.join("target").join("build.bin")).unwrap(), "chaud");
        assert!(!one.join("brouillon.txt").exists());
        assert_eq!(git_text(&one, &["branch", "--show-current"]).unwrap().trim(), "zyvro/T-3");

        // Une tâche qui n'est plus en vie (intention abandonnée) libère le sien.
        let alive = |t: TaskId| t != TaskId(2);
        assert_eq!(take_slot(&dir, TaskId(4), 2, &alive).unwrap(), Some(slot_dir(&dir, 2)));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn zyvro_commits_even_when_git_has_no_identity() {
        let dir = repo("identite");
        // Le dépôt d'essai a une identité locale : on la retire, comme sur une machine sans user.name.
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        run(&["config", "--unset", "user.name"]);
        run(&["config", "--unset", "user.email"]);
        let configured = Command::new("git").arg("-C").arg(&dir).args(["var", "GIT_AUTHOR_IDENT"]).output().unwrap().status.success();
        let identity = commit_identity(&dir);
        if configured {
            assert_eq!(identity, None, "Git en a déjà une : on n’y touche pas");
        } else {
            assert_eq!(identity, Some(("zyvro".to_owned(), "zyvro@localhost".to_owned())), "celle du dernier commit");
        }
        // Une fusion (et son commit) passe dans tous les cas.
        let branch = || {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&dir).args(["checkout", "-q", "-b", "zyvro/T-1"]);
            assert!(cmd.output().unwrap().status.success());
        };
        branch();
        std::fs::write(dir.join("A.md"), "a\n").unwrap();
        run(&["add", "A.md"]);
        run(&["commit", "-q", "-m", "Travail"]);
        run(&["checkout", "-q", "main"]);
        assert!(matches!(merge_task(&dir, TaskId(1), "A"), MergeOutcome::Merged { .. }));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_whole_intention_can_be_undone_in_one_commit() {
        let dir = repo("intention");
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        let start = git_text(&dir, &["rev-parse", "HEAD^{tree}"]).unwrap();
        commit_on_branch(&dir, "zyvro/T-1", "A.md", "a\n");
        let MergeOutcome::Merged { commit: first, .. } = merge_task(&dir, TaskId(1), "A") else { panic!() };
        // T-2 casse main : annulée, puis reprise avec la recette et refusionnée.
        commit_on_branch(&dir, "zyvro/T-2", "B.md", "b\n");
        let MergeOutcome::Merged { commit: broken, .. } = merge_task(&dir, TaskId(2), "B") else { panic!() };
        let undo = revert_merge(&dir, &broken, "Annule la fusion de T-2 : main ne passait plus").unwrap();
        run(&["checkout", "-q", "zyvro/T-2"]);
        run(&["merge", "-q", "--no-edit", INTEGRATION]);
        run(&["revert", "--no-edit", &undo]);
        std::fs::write(dir.join("B.md"), "b corrigé\n").unwrap();
        run(&["commit", "-qam", "Corrige B"]);
        run(&["checkout", "-q", "main"]);
        assert!(matches!(merge_task(&dir, TaskId(2), "B"), MergeOutcome::Merged { .. }));
        // T-30 n'est pas T-3 ; et une autre intention ne compte pas.
        commit_on_branch(&dir, "zyvro/T-30", "C.md", "c\n");
        let c = merge_task(&dir, TaskId(30), "C");
        assert!(matches!(c, MergeOutcome::Merged { .. }), "{c:?}");

        let merges = live_merges(&dir, &[TaskId(1), TaskId(2), TaskId(3)]).unwrap();
        assert_eq!(merges.iter().map(|(_, t)| *t).collect::<Vec<_>>(), vec![TaskId(2), TaskId(1)], "la fusion annulée de T-2 ne compte plus");
        assert!(merges[1].0.starts_with(&first));
        let shas: Vec<String> = merges.into_iter().map(|(sha, _)| sha).collect();
        revert_merges(&dir, &shas, "Annule l’intention I-1").unwrap();
        assert!(matches!(follow(&dir), Follow::Advanced(_)), "main suit la branche d’Atlas Editor");
        assert!(!dir.join("A.md").exists() && !dir.join("B.md").exists());
        assert!(dir.join("C.md").exists(), "le travail des autres intentions reste");
        run(&["rm", "-q", "C.md"]);
        run(&["commit", "-qm", "Retire C"]);
        assert_eq!(git_text(&dir, &["rev-parse", "HEAD^{tree}"]).unwrap(), start, "main revient à son état d’avant");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_slot_whose_folder_was_wiped_is_rebuilt_without_touching_the_project() {
        // Ce qui est arrivé sur kage : `.zyvro/` effacé à la main, Git connaît
        // encore slot-1 (détaché), puis le dossier réapparaît vide. Les commandes
        // de l'emplacement remontaient au dépôt du projet : reset --hard, clean
        // et switch sur le dossier de l'humain.
        let dir = repo("efface");
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        let nobody = |_: TaskId| false;
        let slot = take_slot(&dir, TaskId(1), 1, &nobody).unwrap().unwrap();
        run(&["-C", &slot.display().to_string(), "switch", "--quiet", "--detach"]);
        std::fs::write(dir.join("notes.txt"), "à moi
").unwrap();
        std::fs::write(dir.join("README.md"), "# Projet

En cours d'écriture.
").unwrap();

        // Dossier disparu : l'emplacement est recréé.
        std::fs::remove_dir_all(dir.join(DATA_DIR)).unwrap();
        let again = take_slot(&dir, TaskId(2), 1, &nobody).unwrap().unwrap();
        assert!(is_worktree(&again));
        assert_eq!(current_branch(&again).as_deref(), Some("zyvro/T-2"));

        // Dossier vide : pareil.
        run(&["-C", &again.display().to_string(), "switch", "--quiet", "--detach"]);
        std::fs::remove_dir_all(&again).unwrap();
        std::fs::create_dir_all(&again).unwrap();
        assert!(!is_worktree(&again));
        assert_eq!(task_dir(&dir, TaskId(2)), None, "un dossier vide n'est l'emplacement de personne");
        let third = take_slot(&dir, TaskId(3), 1, &nobody).unwrap().unwrap();
        assert_eq!(current_branch(&third).as_deref(), Some("zyvro/T-3"));

        // Le projet n'a pas bougé : même branche, travail de l'humain intact.
        assert_eq!(current_branch(&dir).as_deref(), Some("main"));
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "à moi
");
        assert!(std::fs::read_to_string(dir.join("README.md")).unwrap().contains("En cours"));
    }

    #[test]
    fn git_never_climbs_out_of_a_zyvro_folder() {
        let dir = repo("plafond");
        let empty = dir.join(DATA_DIR).join("worktrees").join("slot-9");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(ceiling(&empty), Some(dir.join(DATA_DIR).join("worktrees")));
        assert_eq!(ceiling(&dir), None);
        assert!(git_text(&empty, &["rev-parse", "--show-toplevel"]).is_err(), "pas de dépôt au-dessus d'un emplacement");
        assert!(git_text(&dir, &["rev-parse", "--show-toplevel"]).is_ok());
    }

    #[test]
    fn sessions_starting_together_get_different_slots() {
        let dir = repo("ensemble");
        let everyone = |_: TaskId| true;
        let picked: Vec<PathBuf> = std::thread::scope(|scope| {
            let handles: Vec<_> = (1..=3).map(|n| scope.spawn({ let dir = &dir; move || take_slot(dir, TaskId(n), 3, &everyone) })).collect();
            handles.into_iter().map(|h| h.join().unwrap().expect("préparé").expect("un emplacement")).collect()
        });
        let distinct: std::collections::HashSet<&PathBuf> = picked.iter().collect();
        assert_eq!(distinct.len(), 3, "chacune le sien : {picked:?}");
        for n in 1..=3 {
            assert!(task_dir(&dir, TaskId(n)).is_some(), "T-{n} a sa branche dans un emplacement");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_merged_task_still_shows_what_it_brought() {
        let dir = repo("apport");
        commit_on_branch(&dir, "zyvro/T-7", "A.md", "a
");
        let MergeOutcome::Merged { commit, .. } = merge_task(&dir, TaskId(7), "A") else { panic!() };
        cleanup_task(&dir, TaskId(7));
        assert!(task_diff(&dir, TaskId(7)).is_err(), "sa branche est partie");
        let (sha, files) = merged_task_diff(&dir, TaskId(7)).unwrap();
        assert!(sha.starts_with(&commit));
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["A.md"]);
        assert!(merged_task_diff(&dir, TaskId(70)).is_err(), "T-70 n’est pas T-7");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn merges_left_unchecked_are_found_again() {
        let dir = repo("non-verifiees");
        commit_on_branch(&dir, "zyvro/T-1", "A.md", "a\n");
        let MergeOutcome::Merged { commit: first, .. } = merge_task(&dir, TaskId(1), "A") else { panic!() };
        commit_on_branch(&dir, "zyvro/T-12", "B.md", "b\n");
        let MergeOutcome::Merged { commit: second, .. } = merge_task(&dir, TaskId(12), "B") else { panic!() };
        let tasks = |checked: Option<&str>| unchecked_merges(&dir, checked).into_iter().map(|(_, t)| t).collect::<Vec<_>>();
        // Atlas Editor fermé pendant les vérifications : rien n'est couvert.
        assert_eq!(tasks(None), vec![TaskId(12), TaskId(1)], "la plus récente d’abord");
        assert_eq!(tasks(Some(&first)), vec![TaskId(12)], "ce qui précède le commit vérifié est couvert");
        assert_eq!(tasks(Some(&second)), Vec::<TaskId>::new());
        assert_eq!(tasks(Some("0123456789abcdef0123456789abcdef01234567")), vec![TaskId(12), TaskId(1)], "un commit inconnu ne couvre rien");
        // Ce que la branche du projet a déjà n'attend plus rien.
        assert!(matches!(follow(&dir), Follow::Advanced(_)));
        assert!(tasks(None).is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_merge_can_be_reverted_and_the_branch_restored() {
        let dir = repo("revert");
        commit_on_branch(&dir, "zyvro/T-3", "HELLO.md", "Bienvenue !\n");
        let MergeOutcome::Merged { commit, .. } = merge_task(&dir, TaskId(3), "Ajouter HELLO.md") else { panic!("fusion attendue") };
        assert_eq!(merge_changed_files(&dir, &commit).unwrap(), vec!["HELLO.md".to_owned()]);

        let revert = revert_merge(&dir, &commit, "Annule la fusion de T-3").unwrap();
        let zyvro = integration_dir(&dir);
        assert!(!zyvro.join("HELLO.md").exists());
        assert_eq!(git_text(&zyvro, &["log", "-1", "--format=%s"]).unwrap().trim(), "Annule la fusion de T-3");
        assert!(branch_exists(&dir, "zyvro/T-3"), "la branche reste, pour reprendre le travail");

        // La recette donnée à la session : intégrer la branche d'Atlas Editor, annuler l'annulation.
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        run(&["checkout", "-q", "zyvro/T-3"]);
        run(&["merge", "-q", "--no-edit", INTEGRATION]);
        assert!(!dir.join("HELLO.md").exists(), "la branche d’Atlas Editor apporte l'annulation");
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
                assert_eq!(into, INTEGRATION);
                assert!(!commit.is_empty());
            }
            other => panic!("fusion attendue, obtenu {other:?}"),
        }
        assert!(!dir.join("HELLO.md").exists(), "le dossier du projet n’est pas touché par la fusion");
        assert_eq!(follow(&dir), Follow::Advanced(2), "puis main suit : le commit de la tâche et la fusion");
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
                assert_eq!(into, INTEGRATION);
            }
            other => panic!("conflit attendu, obtenu {other:?}"),
        }
        // Fusion annulée : rien en cours, main intact.
        assert!(!dir.join(".git").join("worktrees").join("integration").join("MERGE_HEAD").exists());
        assert!(!is_dirty(&integration_dir(&dir)));
        assert_eq!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "# Projet\n\nVersion de main.\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn your_uncommitted_changes_never_block_zyvro_and_main_follows_once_clean() {
        let dir = repo("dirty");
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        commit_on_branch(&dir, "zyvro/T-3", "A.md", "a\n");
        std::fs::write(dir.join("README.md"), "modifié sans commit\n").unwrap();
        assert!(matches!(merge_task(&dir, TaskId(3), "A"), MergeOutcome::Merged { .. }), "la fusion se fait chez Atlas Editor");
        assert_eq!(follow(&dir), Follow::Dirty(2), "main attend ton dossier");
        assert_eq!(std::fs::read_to_string(dir.join("README.md")).unwrap(), "modifié sans commit\n", "ton travail en cours reste");
        run(&["checkout", "--", "README.md"]);
        assert_eq!(follow(&dir), Follow::Advanced(2));
        assert!(dir.join("A.md").exists());
        assert_eq!(follow(&dir), Follow::UpToDate);

        // Tu commites de ton côté pendant qu'Atlas Editor fusionne : ton travail est intégré d'abord.
        commit_on_branch(&dir, "zyvro/T-4", "B.md", "b\n");
        std::fs::write(dir.join("MOI.md"), "à moi\n").unwrap();
        run(&["add", "MOI.md"]);
        run(&["commit", "-qm", "Mon travail"]);
        assert!(matches!(merge_task(&dir, TaskId(4), "B"), MergeOutcome::Merged { .. }));
        assert!(integration_dir(&dir).join("MOI.md").exists(), "ton commit est dans la branche d’Atlas Editor");
        assert!(matches!(follow(&dir), Follow::Advanced(_)));
        assert!(dir.join("B.md").exists() && dir.join("MOI.md").exists());
        // Puis encore un commit à toi seul : la branche d'Atlas Editor le reprend.
        std::fs::write(dir.join("MOI.md"), "encore\n").unwrap();
        run(&["commit", "-qam", "Encore moi"]);
        assert_eq!(follow(&dir), Follow::UpToDate, "rien de neuf chez Atlas Editor");
        assert_eq!(merge_task(&dir, TaskId(9), "absente"), MergeOutcome::Missing);
        std::fs::remove_dir_all(dir).ok();
    }

    /// Le cas de bot-bcso le 2 décembre : `git add -A` avait commité `.zyvro/`
    /// avant qu'Atlas Editor ne l'exclue ; son journal changeant sans cesse, main ne
    /// suivait jamais et onze fusions sont restées chez Atlas Editor.
    #[test]
    fn a_committed_zyvro_folder_never_holds_main_back_and_can_leave_git() {
        let dir = repo("tracked");
        let run = |args: &[&str]| assert!(git(&dir, args).unwrap().status.success(), "git {args:?}");
        std::fs::create_dir_all(dir.join(".zyvro").join("logs")).unwrap();
        std::fs::write(dir.join(".zyvro").join("events.jsonl"), "{}
").unwrap();
        std::fs::write(dir.join(".zyvro").join("logs").join("m.jsonl"), "{}
").unwrap();
        run(&["add", "-f", ".zyvro"]);
        run(&["commit", "-qm", "initial commit"]);
        assert!(tracks_data_dir(&dir));
        commit_on_branch(&dir, "zyvro/T-1", "A.md", "a
");
        assert!(matches!(merge_task(&dir, TaskId(1), "A"), MergeOutcome::Merged { .. }));
        // Le journal avance pendant ce temps.
        std::fs::write(dir.join(".zyvro").join("events.jsonl"), "{}
{}
").unwrap();
        assert!(matches!(follow(&dir), Follow::Advanced(_)), "le journal ne compte pas comme ton travail");
        assert!(dir.join("A.md").exists());

        // Retiré du suivi : les fichiers restent, l'historique ne les reprend plus.
        let commit = untrack_data_dir(&dir).expect("retrait");
        assert!(!commit.is_empty());
        assert!(!tracks_data_dir(&dir));
        assert_eq!(std::fs::read_to_string(dir.join(".zyvro").join("events.jsonl")).unwrap(), "{}
{}
");
        assert!(dir.join(".zyvro").join("logs").join("m.jsonl").exists());
        assert!(!is_dirty(&dir));
        // La suite des fusions passe toujours, et main suit sans rien effacer.
        commit_on_branch(&dir, "zyvro/T-2", "B.md", "b
");
        assert!(matches!(merge_task(&dir, TaskId(2), "B"), MergeOutcome::Merged { .. }));
        assert!(matches!(follow(&dir), Follow::Advanced(_)));
        assert!(dir.join("B.md").exists() && dir.join(".zyvro").join("events.jsonl").exists());

        // Quelque chose d'indexé par l'humain : le retrait ne l'emporte pas avec lui.
        let other = repo("tracked-staged");
        std::fs::create_dir_all(other.join(".zyvro")).unwrap();
        std::fs::write(other.join(".zyvro").join("events.jsonl"), "{}
").unwrap();
        assert!(git(&other, &["add", "-f", ".zyvro"]).unwrap().status.success());
        assert!(git(&other, &["commit", "-qm", "journal"]).unwrap().status.success());
        std::fs::write(other.join("README.md"), "à moi
").unwrap();
        assert!(git(&other, &["add", "README.md"]).unwrap().status.success());
        assert!(untrack_data_dir(&other).is_err());
        assert!(tracks_data_dir(&other));
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(other).ok();
    }

    /// Le dépôt d'AGE : origin/main suivi, et l'humain poussait à la main
    /// après chaque intention. Atlas Editor pousse lui-même, et intègre d'abord ce que
    /// l'amont a reçu d'ailleurs.
    #[test]
    fn zyvro_pushes_to_the_upstream_and_takes_in_what_arrived_there() {
        let dir = repo("publish");
        assert_eq!(upstream(&dir), None, "pas d'amont : rien à pousser");
        let remote = dir.with_extension("remote.git");
        assert!(git(&dir, &["init", "-q", "--bare", "-b", "main", &remote.display().to_string()]).unwrap().status.success());
        git_text(&dir, &["remote", "add", "origin", &remote.display().to_string()]).unwrap();
        git_text(&dir, &["push", "-q", "-u", "origin", "main"]).unwrap();
        let up = upstream(&dir).expect("amont");
        assert_eq!((up.remote.as_str(), up.branch.as_str()), ("origin", "main"));
        assert!(!up.on_github());

        commit_on_branch(&dir, "zyvro/T-1", "HELLO.md", "Bienvenue !\n");
        assert!(matches!(merge_task(&dir, TaskId(1), "Ajouter HELLO.md"), MergeOutcome::Merged { .. }));
        // Pendant ce temps, l'amont reçoit un commit d'ailleurs (une PR fusionnée sur GitHub).
        let elsewhere = dir.with_extension("elsewhere");
        git_text(&dir, &["clone", "-q", &remote.display().to_string(), &elsewhere.display().to_string()]).unwrap();
        for args in [&["config", "user.name", "x"][..], &["config", "user.email", "x@x"], &["config", "core.autocrlf", "false"]] {
            git_text(&elsewhere, args).unwrap();
        }
        std::fs::write(elsewhere.join("CI.md"), "ci\n").unwrap();
        git_text(&elsewhere, &["add", "."]).unwrap();
        git_text(&elsewhere, &["commit", "-q", "-m", "Ajoute la CI"]).unwrap();
        git_text(&elsewhere, &["push", "-q"]).unwrap();

        let pushed = publish(&dir, &up).expect("push");
        let remote_head = git_text(&remote, &["rev-parse", "refs/heads/main"]).unwrap();
        assert_eq!(remote_head.trim(), pushed);
        let files = git_text(&remote, &["ls-tree", "--name-only", "refs/heads/main"]).unwrap();
        assert!(files.contains("HELLO.md") && files.contains("CI.md"), "{files}");
        assert_eq!(follow(&dir), Follow::Advanced(4), "main suit : la tâche, sa fusion, le commit d'ailleurs et son intégration");
        assert_eq!(publish(&dir, &up).unwrap(), pushed, "rien de neuf : le même commit");

        // Un amont qui modifie les mêmes lignes : rien ne part, et la branche d'Atlas Editor reste propre.
        git_text(&elsewhere, &["pull", "-q", "--ff-only"]).unwrap();
        std::fs::write(elsewhere.join("README.md"), "ailleurs\n").unwrap();
        git_text(&elsewhere, &["commit", "-q", "-am", "Change le README"]).unwrap();
        git_text(&elsewhere, &["push", "-q"]).unwrap();
        commit_on_branch(&dir, "zyvro/T-2", "README.md", "ici\n");
        assert!(matches!(merge_task(&dir, TaskId(2), "Changer le README"), MergeOutcome::Merged { .. }));
        let err = publish(&dir, &up).unwrap_err();
        assert!(err.contains("README.md"), "{err}");
        assert!(!is_dirty(&integration_dir(&dir)));
        for d in [dir, remote, elsewhere] {
            std::fs::remove_dir_all(d).ok();
        }
    }
}
