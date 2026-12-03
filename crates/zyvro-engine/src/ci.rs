//! La CI d'un dépôt GitHub, lue avec le GitHub CLI (`gh`) déjà connecté sur
//! la machine : les workflows lancés pour un commit, leurs jobs, et la fin du
//! journal de ceux qui échouent. Rien ici n'écrit sur GitHub.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;
use zyvro_core::remote::CiRun;

/// Ce qu'Atlas Editor garde du journal des jobs en échec, au plus.
const LOG_LINES: usize = 80;
const LOG_CHARS: usize = 5_000;

fn gh(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("gh");
    cmd.current_dir(root).args(args).stdin(Stdio::null()).env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console.
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "le GitHub CLI (gh) n’est pas installé".to_owned() } else { format!("gh : {e}") })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() { format!("gh {} a échoué", args.join(" ")) } else { err })
    }
}

/// `gh` est là et connecté à GitHub ; sinon, pourquoi la CI ne peut pas être suivie.
pub fn ready(root: &Path) -> Result<(), String> {
    gh(root, &["auth", "status", "--hostname", "github.com"]).map(|_| ()).map_err(|e| {
        if e.contains("not installed") || e.contains("pas installé") { e } else { "le GitHub CLI n’est pas connecté (gh auth login)".to_owned() }
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhRun {
    database_id: u64,
    #[serde(default)]
    workflow_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    conclusion: String,
    #[serde(default)]
    url: String,
}

/// Les workflows lancés pour ce commit ; `conclusion` reste vide tant qu'un run tourne.
pub fn runs(root: &Path, commit: &str) -> Result<Vec<CiRun>, String> {
    let text = gh(root, &["run", "list", "--commit", commit, "--limit", "30", "--json", "databaseId,name,workflowName,status,conclusion,url"])?;
    parse_runs(&text)
}

fn parse_runs(text: &str) -> Result<Vec<CiRun>, String> {
    let list: Vec<GhRun> = serde_json::from_str(text).map_err(|e| format!("réponse de gh illisible : {e}"))?;
    Ok(list
        .into_iter()
        .map(|r| CiRun {
            id: r.database_id,
            name: if r.workflow_name.is_empty() { r.name } else { r.workflow_name },
            url: r.url,
            conclusion: if r.status == "completed" { r.conclusion } else { String::new() },
            jobs: 0,
            failed_jobs: Vec::new(),
        })
        .collect())
}

#[derive(Deserialize)]
struct GhJobs {
    #[serde(default)]
    jobs: Vec<GhJob>,
}

#[derive(Deserialize)]
struct GhJob {
    #[serde(default)]
    name: String,
    #[serde(default)]
    conclusion: String,
}

/// Complète un run terminé : le nombre de ses jobs et ceux qui ont échoué.
pub fn add_jobs(root: &Path, run: &mut CiRun) {
    let Ok(text) = gh(root, &["run", "view", &run.id.to_string(), "--json", "jobs"]) else { return };
    let Ok(jobs) = serde_json::from_str::<GhJobs>(&text) else { return };
    run.jobs = jobs.jobs.len() as u32;
    run.failed_jobs = jobs.jobs.into_iter().filter(|j| matches!(j.conclusion.as_str(), "failure" | "timed_out" | "cancelled" | "startup_failure")).map(|j| j.name).collect();
}

/// La fin du journal des jobs en échec d'un run, pour que le manager sache quoi corriger.
pub fn failed_log(root: &Path, run: u64) -> Option<String> {
    let text = gh(root, &["run", "view", &run.to_string(), "--log-failed"]).ok()?;
    Some(tail(&text))
}

/// Les dernières lignes, sans le préfixe horodaté que GitHub met à chacune.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(LOG_LINES);
    let mut out = String::new();
    for line in &lines[start..] {
        // « job\tétape\t2026-12-03T09:21:44.1234567Z message »
        let message = line.rsplit('\t').next().unwrap_or(line);
        let message = match message.split_once(' ') {
            Some((stamp, rest)) if stamp.len() > 20 && stamp.ends_with('Z') && stamp.as_bytes()[4] == b'-' => rest,
            _ => message,
        };
        let job = line.split('\t').next().unwrap_or("");
        out.push_str(&format!("{job} | {message}\n"));
    }
    if out.chars().count() > LOG_CHARS {
        let skip = out.chars().count() - LOG_CHARS;
        out = format!("…{}", out.chars().skip(skip).collect::<String>());
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_as_gh_lists_them() {
        // La réponse réelle de gh pour le dernier push d'AGE, plus un run en cours.
        let text = r#"[{"conclusion":"success","databaseId":47075610087,"name":"CI","status":"completed","url":"https://github.com/Convicts42/AGE/actions/runs/47075610087","workflowName":"CI"},
            {"conclusion":"","databaseId":2,"name":"Lint","status":"in_progress","url":"u","workflowName":""}]"#;
        let runs = parse_runs(text).unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].conclusion, "success");
        assert_eq!(runs[0].url, "https://github.com/Convicts42/AGE/actions/runs/47075610087");
        assert_eq!(runs[1].conclusion, "", "en cours");
        assert_eq!(runs[1].name, "Lint");
    }

    #[test]
    fn the_failed_log_keeps_the_messages_not_the_timestamps() {
        let log = "Linux (Debug)\tRun CoreTests\t2026-12-03T09:21:44.1234567Z [FAIL] Tasks.Shutdown\nLinux (Debug)\tRun CoreTests\t2026-12-03T09:21:44.2234567Z ##[error]Process completed with exit code 1.\n";
        assert_eq!(tail(log), "Linux (Debug) | [FAIL] Tasks.Shutdown\nLinux (Debug) | ##[error]Process completed with exit code 1.");
    }
}
