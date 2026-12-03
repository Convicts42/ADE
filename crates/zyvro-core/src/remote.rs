//! Le dépôt distant : quand une intention est prête, Atlas Editor pousse la branche
//! du projet vers son amont (`origin/main`) et suit la CI que ce push
//! déclenche. Son résultat va au manager pour le bilan, puis à l'humain dans
//! la livraison : personne n'a à pousser ni à recopier l'adresse d'un run.

use serde::{Deserialize, Serialize};

use crate::ids::IntentId;

/// Un push d'Atlas Editor pour une intention, et ce que la CI en a dit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub intent: IntentId,
    /// Le dépôt distant (`origin`) et sa branche (`main`).
    pub remote: String,
    pub branch: String,
    /// Le commit poussé, en entier ; vide si le push n'a pas pu se faire.
    #[serde(default)]
    pub commit: String,
    /// Pourquoi le push a échoué (refusé, pas d'accès, conflit avec l'amont).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ci: CiReport,
    pub at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiVerdict {
    /// Tous les workflows lancés pour ce commit ont réussi.
    Passed,
    /// Au moins un a échoué.
    Failed,
    /// Aucun workflow n'a démarré pour ce commit.
    None,
    /// Atlas Editor ne peut pas lire la CI (pas de GitHub CLI, pas connecté, dépôt hors GitHub).
    Unavailable,
    /// Toujours en cours après le délai d'attente.
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiReport {
    pub verdict: CiVerdict,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<CiRun>,
    /// Pourquoi la CI n'est pas lisible, ou la fin du journal des jobs en échec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl CiReport {
    pub fn without(verdict: CiVerdict, note: impl Into<String>) -> Self {
        Self { verdict, runs: Vec::new(), note: Some(note.into()) }
    }

    /// Le verdict d'un ensemble de runs terminés.
    pub fn of(runs: Vec<CiRun>, note: Option<String>) -> Self {
        let verdict = if runs.is_empty() {
            CiVerdict::None
        } else if runs.iter().all(CiRun::passed) {
            CiVerdict::Passed
        } else {
            CiVerdict::Failed
        };
        Self { verdict, runs, note }
    }

    /// Une ligne : « CI réussie (CI : 6 jobs) ».
    pub fn summary(&self) -> String {
        let runs = || {
            self.runs
                .iter()
                .map(|r| if r.jobs > 0 { format!("{} : {} job{}", r.name, r.jobs, if r.jobs > 1 { "s" } else { "" }) } else { r.name.clone() })
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self.verdict {
            CiVerdict::Passed => format!("CI réussie ({})", runs()),
            CiVerdict::Failed => {
                let failed: Vec<String> = self.runs.iter().filter(|r| !r.passed()).flat_map(|r| if r.failed_jobs.is_empty() { vec![r.name.clone()] } else { r.failed_jobs.clone() }).collect();
                format!("CI en échec : {}", failed.join(", "))
            }
            CiVerdict::None => "aucune CI n’a démarré pour ce commit".to_owned(),
            CiVerdict::Unavailable => format!("CI non suivie : {}", self.note.as_deref().unwrap_or("illisible")),
            CiVerdict::TimedOut => format!("CI toujours en cours après l’attente ({})", runs()),
        }
    }
}

/// Un workflow lancé pour le commit poussé.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiRun {
    pub id: u64,
    pub name: String,
    pub url: String,
    /// `success`, `failure`, `cancelled`… ; vide tant qu'il tourne.
    #[serde(default)]
    pub conclusion: String,
    /// Ses jobs, au total.
    #[serde(default)]
    pub jobs: u32,
    /// Les jobs en échec, par leur nom (« macOS (Release) »).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_jobs: Vec<String>,
}

impl CiRun {
    /// Une conclusion qui ne bloque pas : réussi, ou volontairement sauté.
    pub fn passed(&self) -> bool {
        matches!(self.conclusion.as_str(), "success" | "skipped" | "neutral")
    }
}

impl Publication {
    pub fn short_commit(&self) -> &str {
        &self.commit[..self.commit.len().min(7)]
    }

    /// Le push a eu lieu et la CI ne dit pas non.
    pub fn ok(&self) -> bool {
        self.error.is_none() && self.ci.verdict != CiVerdict::Failed
    }

    /// Une ligne pour la livraison et le fil.
    pub fn summary(&self) -> String {
        match &self.error {
            Some(e) => format!("Pas poussé sur {}/{} : {e}", self.remote, self.branch),
            None => format!("Poussé sur {}/{} ({}) · {}", self.remote, self.branch, self.short_commit(), self.ci.summary()),
        }
    }

    /// Ce que le manager reçoit au bilan : le résultat, les adresses des runs
    /// (sa preuve pour un critère de jalon) et, en cas d'échec, la fin du journal.
    pub fn for_manager(&self) -> String {
        let mut text = format!("Dépôt distant : {}.", self.summary());
        for run in &self.ci.runs {
            let state = if run.conclusion.is_empty() { "en cours" } else { run.conclusion.as_str() };
            text.push_str(&format!("\n- {} : {state}, {} ({} jobs)", run.name, run.url, run.jobs));
            if !run.failed_jobs.is_empty() {
                text.push_str(&format!(", en échec : {}", run.failed_jobs.join(", ")));
            }
        }
        match self.ci.verdict {
            CiVerdict::Failed => {
                if let Some(log) = &self.ci.note {
                    text.push_str(&format!("\nFin du journal des jobs en échec :\n{log}"));
                }
                text.push_str("\nLa CI échoue sur ce que cette intention a livré : planifie la correction (zyvro_plan_commit) avant de conclure ; Atlas Editor repoussera et relancera la CI.");
            }
            CiVerdict::Passed => text.push_str("\nCes runs sont la preuve à citer pour un critère qui demande la CI."),
            _ => {}
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, conclusion: &str, failed: &[&str]) -> CiRun {
        CiRun { id: 1, name: name.into(), url: "https://github.com/o/r/actions/runs/1".into(), conclusion: conclusion.into(), jobs: 6, failed_jobs: failed.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn the_verdict_follows_every_run() {
        assert_eq!(CiReport::of(vec![], None).verdict, CiVerdict::None);
        assert_eq!(CiReport::of(vec![run("CI", "success", &[]), run("Lint", "skipped", &[])], None).verdict, CiVerdict::Passed);
        let failed = CiReport::of(vec![run("CI", "success", &[]), run("Tests", "failure", &["macOS (Release)"])], Some("error: x".into()));
        assert_eq!(failed.verdict, CiVerdict::Failed);
        assert_eq!(failed.summary(), "CI en échec : macOS (Release)");
        assert_eq!(CiReport::of(vec![run("CI", "success", &[])], None).summary(), "CI réussie (CI : 6 jobs)");
    }

    #[test]
    fn the_manager_gets_the_run_addresses_and_the_failing_log() {
        let p = Publication {
            intent: IntentId(10),
            remote: "origin".into(),
            branch: "main".into(),
            commit: "679bcfe5d4d2933dba9f6e97d3c9a634dde34e15".into(),
            error: None,
            ci: CiReport::of(vec![run("CI", "failure", &["Linux (Debug)"])], Some("FAILED Tasks.cpp:12".into())),
            at: 1,
        };
        assert_eq!(p.summary(), "Poussé sur origin/main (679bcfe) · CI en échec : Linux (Debug)");
        let text = p.for_manager();
        assert!(text.contains("https://github.com/o/r/actions/runs/1"));
        assert!(text.contains("FAILED Tasks.cpp:12"));
        assert!(text.contains("zyvro_plan_commit"));
        assert!(!p.ok());
        let refused = Publication { error: Some("non-fast-forward".into()), commit: String::new(), ..p };
        assert_eq!(refused.summary(), "Pas poussé sur origin/main : non-fast-forward");
    }
}
