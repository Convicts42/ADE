//! Les vérifications du projet : build, tests et format, lancés par Zyvro
//! lui-même sur la branche d'une tâche avant toute relecture. Une session peut
//! dire « tests passés » ; Zyvro le constate, sur le commit qu'on relira.
//!
//! Ces commandes exécutent du code écrit par les sessions : elles ne tournent
//! qu'une fois acceptées par l'humain.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::work::{GateKind, GateState};

/// Échecs de vérification renvoyés à la session au plus avant que l'humain tranche.
pub const MAX_CHECK_ROUNDS: usize = 2;
/// Fin de sortie gardée pour la session et l'humain (le reste est sur disque).
pub const OUTPUT_TAIL: usize = 3_000;
/// Passages gardés par tâche.
pub const RUNS_KEPT: usize = 5;

/// Les commandes de vérification du projet ; une commande absente n'est pas lancée.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Checks {
    /// Compiler (« cargo build »).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Lancer les tests (« cargo test »).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<String>,
    /// Vérifier le format ou le lint (« cargo fmt --check »).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

impl Checks {
    /// Les commandes à lancer, dans l'ordre : build, tests, format.
    pub fn commands(&self) -> Vec<(GateKind, &str)> {
        [(GateKind::Build, &self.build), (GateKind::Tests, &self.tests), (GateKind::Format, &self.format)]
            .into_iter()
            .filter_map(|(gate, cmd)| cmd.as_deref().map(|c| (gate, c)))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.commands().is_empty()
    }

    /// Cette barrière est tenue par Zyvro, pas déclarée par la session.
    pub fn owns(&self, gate: GateKind) -> bool {
        self.commands().iter().any(|(g, _)| *g == gate)
    }

    /// Sans espaces superflus ; une commande vide n'en est pas une.
    pub fn normalized(self) -> Self {
        let clean = |c: Option<String>| c.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        Self { build: clean(self.build), tests: clean(self.tests), format: clean(self.format) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    /// Pas lancée : le build avait déjà échoué.
    Skipped,
    TimedOut,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Passed => "réussi",
            CheckStatus::Failed => "en échec",
            CheckStatus::Skipped => "pas lancé",
            CheckStatus::TimedOut => "délai dépassé",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResult {
    pub gate: GateKind,
    pub command: String,
    pub status: CheckStatus,
    pub duration_ms: u64,
    /// Fin de la sortie (stdout et stderr mêlés).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

/// Un passage des vérifications sur un commit de la branche d'une tâche.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckRun {
    pub commit: String,
    /// Le worktree avait des modifications non commitées : rien n'a été lancé.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
    pub results: Vec<CheckResult>,
    pub at: u64,
}

impl CheckRun {
    pub fn passed(&self) -> bool {
        !self.dirty && self.results.iter().all(|r| r.status == CheckStatus::Passed)
    }

    /// L'état de la barrière après ce passage.
    pub fn gate_state(&self, gate: GateKind) -> GateState {
        if self.dirty {
            return GateState::Failed;
        }
        match self.results.iter().find(|r| r.gate == gate).map(|r| r.status) {
            Some(CheckStatus::Passed) => GateState::Passed,
            Some(CheckStatus::Failed | CheckStatus::TimedOut) => GateState::Failed,
            Some(CheckStatus::Skipped) | None => GateState::Pending,
        }
    }

    fn short_commit(&self) -> &str {
        &self.commit[..self.commit.len().min(7)]
    }

    /// « build réussi · tests en échec ».
    pub fn summary(&self) -> String {
        if self.dirty {
            return "pas lancées : modifications non commitées dans le worktree".to_owned();
        }
        self.results.iter().map(|r| format!("{} {}", r.gate.label(), r.status.label())).collect::<Vec<_>>().join(" · ")
    }

    /// Ce que la session reçoit pour corriger.
    pub fn feedback(&self) -> String {
        if self.dirty {
            return "ton worktree a des modifications non commitées. Committe tout ce qui fait partie de la tâche (et retire le reste) : Zyvro ne vérifie et ne relit que ce qui est commité.".to_owned();
        }
        let mut text = format!("les vérifications du projet échouent sur ta branche (commit {}).", self.short_commit());
        for r in self.results.iter().filter(|r| matches!(r.status, CheckStatus::Failed | CheckStatus::TimedOut)) {
            text.push_str(&format!("\n\n{} (`{}`) : {}.", r.gate.label(), r.command, r.status.label()));
            if !r.output.trim().is_empty() {
                text.push_str(&format!(" Fin de la sortie :\n```\n{}\n```", r.output.trim_end()));
            }
        }
        text
    }
}

/// Garde la fin d'une sortie, sur une limite de caractère.
pub fn tail(output: &str) -> String {
    if output.len() <= OUTPUT_TAIL {
        return output.to_owned();
    }
    let start = (output.len() - OUTPUT_TAIL..output.len()).find(|&i| output.is_char_boundary(i)).unwrap_or(output.len());
    format!("…{}", &output[start..])
}

/// Les commandes devinées d'après les fichiers du dépôt (`read` lit un fichier
/// à la racine). Rien de deviné n'est lancé sans l'accord de l'humain.
pub fn detect(read: impl Fn(&str) -> Option<String>) -> Checks {
    if read("Cargo.toml").is_some() {
        return Checks {
            build: Some("cargo build".into()),
            tests: Some("cargo test".into()),
            format: Some("cargo fmt --check".into()),
        };
    }
    if let Some(package) = read("package.json") {
        let scripts = serde_json::from_str::<Value>(&package).ok().map(|p| p["scripts"].clone()).unwrap_or(Value::Null);
        let has = |name: &str| scripts[name].as_str().is_some_and(|s| !s.contains("no test specified"));
        let pm = if read("pnpm-lock.yaml").is_some() {
            "pnpm"
        } else if read("yarn.lock").is_some() {
            "yarn"
        } else {
            "npm"
        };
        let format = if has("format:check") {
            Some(format!("{pm} run format:check"))
        } else if has("lint") {
            Some(format!("{pm} run lint"))
        } else {
            None
        };
        return Checks {
            build: has("build").then(|| format!("{pm} run build")),
            tests: has("test").then(|| format!("{pm} test")),
            format,
        };
    }
    if read("go.mod").is_some() {
        return Checks { build: Some("go build ./...".into()), tests: Some("go test ./...".into()), format: None };
    }
    let pyproject = read("pyproject.toml").unwrap_or_default();
    let pytest = pyproject.contains("pytest") || read("pytest.ini").is_some() || read("conftest.py").is_some();
    if pytest || pyproject.contains("[tool.ruff") {
        return Checks {
            build: None,
            tests: pytest.then(|| "python -m pytest -q".into()),
            format: pyproject.contains("[tool.ruff").then(|| "ruff check .".into()),
        };
    }
    Checks::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let files: Vec<(String, String)> = files.iter().map(|(n, c)| ((*n).to_owned(), (*c).to_owned())).collect();
        move |name| files.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone())
    }

    #[test]
    fn detects_the_usual_projects() {
        let rust = detect(repo(&[("Cargo.toml", "[package]")]));
        assert_eq!(rust.commands(), vec![(GateKind::Build, "cargo build"), (GateKind::Tests, "cargo test"), (GateKind::Format, "cargo fmt --check")]);

        let node = detect(repo(&[("package.json", r#"{"scripts":{"test":"node test.js","lint":"eslint ."}}"#), ("pnpm-lock.yaml", "")]));
        assert_eq!(node, Checks { build: None, tests: Some("pnpm test".into()), format: Some("pnpm run lint".into()) });

        // Le test par défaut de « npm init » n'est pas un test.
        let placeholder = detect(repo(&[("package.json", r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#)]));
        assert!(placeholder.is_empty());

        let python = detect(repo(&[("pyproject.toml", "[tool.pytest.ini_options]\n[tool.ruff]")]));
        assert_eq!(python.commands().len(), 2);
        assert!(detect(repo(&[("README.md", "")])).is_empty());
    }

    #[test]
    fn a_run_says_what_failed() {
        let run = CheckRun {
            commit: "82ead9a1234".into(),
            dirty: false,
            results: vec![
                CheckResult { gate: GateKind::Build, command: "npm run build".into(), status: CheckStatus::Passed, duration_ms: 10, output: String::new() },
                CheckResult { gate: GateKind::Tests, command: "npm test".into(), status: CheckStatus::Failed, duration_ms: 20, output: "1 test en échec".into() },
            ],
            at: 1,
        };
        assert!(!run.passed());
        assert_eq!(run.summary(), "build réussi · tests en échec");
        assert_eq!((run.gate_state(GateKind::Build), run.gate_state(GateKind::Tests), run.gate_state(GateKind::Format)), (GateState::Passed, GateState::Failed, GateState::Pending));
        assert!(run.feedback().contains("commit 82ead9a"));
        assert!(run.feedback().contains("tests (`npm test`) : en échec. Fin de la sortie :\n```\n1 test en échec\n```"));

        let dirty = CheckRun { dirty: true, results: Vec::new(), ..run };
        assert_eq!(dirty.gate_state(GateKind::Build), GateState::Failed);
        assert!(dirty.feedback().contains("non commitées"));
    }

    #[test]
    fn keeps_the_end_of_long_outputs() {
        let long = format!("{}é fin", "x".repeat(10_000));
        let t = tail(&long);
        assert!(t.starts_with('…') && t.ends_with("é fin") && t.len() <= OUTPUT_TAIL + 4);
        assert_eq!(Checks { build: Some("  ".into()), tests: Some(" cargo test ".into()), format: None }.normalized().commands(), vec![(GateKind::Tests, "cargo test")]);
    }
}
