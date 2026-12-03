//! Les vérifications du projet : build, tests et format, lancés par Atlas Editor
//! lui-même sur la branche d'une tâche avant toute relecture. Une session peut
//! dire « tests passés » ; Atlas Editor le constate, sur le commit qu'on relira.
//!
//! Ces commandes exécutent du code écrit par les sessions : elles ne tournent
//! qu'une fois acceptées par l'humain.
//!
//! Dans un gros workspace, une commande peut se limiter à ce que la tâche a
//! touché : `{packages}` y devient `-p a -p b` (les crates dont un fichier a
//! changé), `--workspace` si la configuration du workspace a changé ; la
//! commande n'est pas lancée si aucune crate n'est concernée.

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
/// Marqueur des crates touchées dans une commande.
pub const PACKAGES: &str = "{packages}";

/// Ce qu'une tâche a touché, en crates Rust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Ces crates (noms de paquets Cargo), triées.
    Packages(Vec<String>),
    /// La configuration du workspace : tout est concerné.
    Workspace,
    /// Aucune crate (documentation, images…).
    Nothing,
}

impl Scope {
    /// Les crates touchées par ces fichiers (chemins relatifs à la racine,
    /// séparateurs `/`). `manifest(dir)` lit `dir/Cargo.toml` (`""` : la racine),
    /// tel qu'il est sur la branche de la tâche.
    pub fn of(changed: &[String], manifest: impl Fn(&str) -> Option<String>) -> Scope {
        let mut packages = Vec::new();
        for path in changed {
            let path = path.replace('\\', "/");
            let root_config = path == "Cargo.toml" || path == "Cargo.lock" || path.starts_with(".cargo/") || path.starts_with("rust-toolchain");
            if root_config {
                return Scope::Workspace;
            }
            // Le manifeste le plus proche, en remontant depuis le fichier.
            let mut dir = path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            loop {
                if let Some(text) = manifest(&dir) {
                    if let Some(name) = package_name(&text) {
                        packages.push(name);
                    }
                    // Un manifeste de workspace seul (la racine) : fichier hors crate.
                    break;
                }
                if dir.is_empty() {
                    break;
                }
                dir = dir.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            }
        }
        packages.sort();
        packages.dedup();
        if packages.is_empty() { Scope::Nothing } else { Scope::Packages(packages) }
    }

    /// La commande à lancer, `{packages}` remplacé ; `None` : rien à vérifier.
    pub fn expand(&self, command: &str) -> Option<String> {
        if !command.contains(PACKAGES) {
            return Some(command.to_owned());
        }
        let arg = match self {
            Scope::Packages(names) => names.iter().map(|n| format!("-p {n}")).collect::<Vec<_>>().join(" "),
            // `cargo fmt` ne connaît pas `--workspace` : tout le workspace, c'est `--all`.
            Scope::Workspace if is_cargo_fmt(command) => "--all".to_owned(),
            Scope::Workspace => "--workspace".to_owned(),
            Scope::Nothing => return None,
        };
        Some(command.replace(PACKAGES, &arg))
    }

    pub fn label(&self) -> String {
        match self {
            Scope::Packages(names) => names.join(", "),
            Scope::Workspace => "tout le workspace".to_owned(),
            Scope::Nothing => "aucune crate".to_owned(),
        }
    }
}

fn is_cargo_fmt(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(2).any(|w| w == ["cargo", "fmt"])
}

/// Le `name` de la section `[package]` d'un Cargo.toml.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package && let Some(rest) = line.strip_prefix("name") {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            return Some(value.trim_matches('"').to_owned());
        }
    }
    None
}

/// Le préfixe fixe d'une commande, avant `{packages}` : ce qu'une session peut
/// lancer sans demander (« cargo xtask gate »).
pub fn command_prefix(command: &str) -> &str {
    command.split(PACKAGES).next().unwrap_or(command).trim_end()
}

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
    /// Après chaque fusion, sur la branche principale, dans le dossier du
    /// projet (« cargo xtask gate --workspace ») ; `{packages}` y désigne les
    /// crates que la fusion a touchées.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_merge: Option<String>,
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

    /// Les commandes de la même chaîne d'outils que les vérifications, qu'une
    /// session peut lancer sans demander : elles ne font rien de plus que les
    /// vérifications déjà accordées (compiler, tester, formater, des parties
    /// choisies du projet). Déduites des vérifications acceptées par l'humain.
    pub fn toolchain_commands(&self) -> Vec<&'static str> {
        let all = [&self.build, &self.tests, &self.format, &self.after_merge];
        let uses = |tool: &str| all.iter().any(|c| c.as_deref().is_some_and(|c| c.split_whitespace().next() == Some(tool)));
        let mut commands = Vec::new();
        if uses("cargo") {
            commands.extend(["cargo test", "cargo check", "cargo build", "cargo clippy", "cargo fmt", "cargo tree", "cargo metadata", "cargo xtask check"]);
        }
        for pm in ["npm", "pnpm", "yarn"] {
            if uses(pm) {
                commands.extend(match pm {
                    "npm" => ["npm test", "npm run test", "npm run lint", "npm run build"],
                    "pnpm" => ["pnpm test", "pnpm run test", "pnpm run lint", "pnpm run build"],
                    _ => ["yarn test", "yarn run test", "yarn run lint", "yarn run build"],
                });
            }
        }
        if uses("go") {
            commands.extend(["go test", "go vet", "go build"]);
        }
        if uses("python") || uses("pytest") || uses("ruff") {
            commands.extend(["python -m pytest", "pytest", "ruff check"]);
        }
        commands
    }

    /// Cette barrière est tenue par Atlas Editor, pas déclarée par la session.
    pub fn owns(&self, gate: GateKind) -> bool {
        self.commands().iter().any(|(g, _)| *g == gate)
    }

    /// Sans espaces superflus ; une commande vide n'en est pas une.
    pub fn normalized(self) -> Self {
        let clean = |c: Option<String>| c.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        Self { build: clean(self.build), tests: clean(self.tests), format: clean(self.format), after_merge: clean(self.after_merge) }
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
    /// Pas lancée : la tâche ne touche aucune crate qu'elle vérifie.
    Unneeded,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Passed => "réussi",
            CheckStatus::Failed => "en échec",
            CheckStatus::Skipped => "pas lancé",
            CheckStatus::TimedOut => "délai dépassé",
            CheckStatus::Unneeded => "rien à vérifier",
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
        !self.dirty && self.results.iter().all(|r| matches!(r.status, CheckStatus::Passed | CheckStatus::Unneeded))
    }

    /// L'état de la barrière après ce passage.
    pub fn gate_state(&self, gate: GateKind) -> GateState {
        if self.dirty {
            return GateState::Failed;
        }
        match self.results.iter().find(|r| r.gate == gate).map(|r| r.status) {
            Some(CheckStatus::Passed | CheckStatus::Unneeded) => GateState::Passed,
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
            return "ton worktree a des modifications non commitées. Committe tout ce qui fait partie de la tâche (et retire le reste) : Atlas Editor ne vérifie et ne relit que ce qui est commité.".to_owned();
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

/// La vérification de la branche principale après la fusion d'une tâche.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MainCheck {
    pub task: crate::ids::TaskId,
    /// La branche qui a reçu la fusion.
    pub into: String,
    /// Le passage, sur le commit de fusion (une seule commande, barrière « fusion »).
    pub run: CheckRun,
    /// Le commit qui a annulé la fusion, si l'humain l'a demandé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_by: Option<String>,
}

impl MainCheck {
    /// Ce que la session reçoit si la fusion est annulée.
    pub fn feedback(&self) -> String {
        let into = &self.into;
        let merge = &self.run.commit[..self.run.commit.len().min(7)];
        let revert = self.reverted_by.as_deref().unwrap_or("?");
        // Après l'annulation d'une fusion, refusionner la branche ne ramène pas
        // ce qui a été annulé : il faut annuler l'annulation sur la branche.
        let mut text = format!(
            "après la fusion de ta branche dans {into} (commit {merge}), la vérification de {into} échoue ; la fusion a été annulée (commit {revert}). Sur ta branche : intègre {into} (git merge {into}), puis rétablis ton travail annulé (git revert --no-edit {revert}), corrige ce qui casse, vérifie, committe, puis repasse en review."
        );
        for r in self.run.results.iter().filter(|r| matches!(r.status, CheckStatus::Failed | CheckStatus::TimedOut)) {
            text.push_str(&format!("\n\n`{}` : {}.", r.command, r.status.label()));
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
    if let Some(root) = read("Cargo.toml") {
        // Un workspace : seulement les crates touchées par la tâche.
        let scoped = if root.contains("[workspace]") { " {packages}" } else { "" };
        return Checks {
            build: Some(format!("cargo build{scoped}")),
            tests: Some(format!("cargo test{scoped}")),
            format: Some(format!("cargo fmt --check{scoped}")),
..Default::default()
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
            after_merge: None,
        };
    }
    if read("go.mod").is_some() {
        return Checks { build: Some("go build ./...".into()), tests: Some("go test ./...".into()), format: None, after_merge: None };
    }
    let pyproject = read("pyproject.toml").unwrap_or_default();
    let pytest = pyproject.contains("pytest") || read("pytest.ini").is_some() || read("conftest.py").is_some();
    if pytest || pyproject.contains("[tool.ruff") {
        return Checks {
            build: None,
            tests: pytest.then(|| "python -m pytest -q".into()),
            format: pyproject.contains("[tool.ruff").then(|| "ruff check .".into()),
..Default::default()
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
        let workspace = detect(repo(&[("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]")]));
        assert_eq!(workspace.tests.as_deref(), Some("cargo test {packages}"));

        let node = detect(repo(&[("package.json", r#"{"scripts":{"test":"node test.js","lint":"eslint ."}}"#), ("pnpm-lock.yaml", "")]));
        assert_eq!(node, Checks { build: None, tests: Some("pnpm test".into()), format: Some("pnpm run lint".into()), after_merge: None });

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
    fn only_the_crates_a_task_touched_are_checked() {
        // Le workspace de kage, en miniature.
        let manifests = |dir: &str| match dir {
            "" => Some("[workspace]\nmembers = [\"crates/*\"]\n[workspace.package]\nname = \"pas-un-paquet\"".to_owned()),
            "crates/kage_core" => Some("[package]\nname = \"kage_core\"\nversion.workspace = true".to_owned()),
            "crates/kage_render3d" => Some("[package]\nname = \"kage_render3d\"".to_owned()),
            "games/hollowfield/app" => Some("[package]\nname = \"hollowfield\"".to_owned()),
            _ => None,
        };
        let changed = |files: &[&str]| files.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>();
        let scope = Scope::of(
            &changed(&["crates/kage_render3d/src/shadow/mod.rs", "crates/kage_core/src/time.rs", "crates/kage_core/CLAUDE.md", "games/hollowfield/app/src/main.rs"]),
            manifests,
        );
        assert_eq!(scope, Scope::Packages(vec!["hollowfield".into(), "kage_core".into(), "kage_render3d".into()]));
        assert_eq!(scope.expand("cargo xtask gate {packages}").as_deref(), Some("cargo xtask gate -p hollowfield -p kage_core -p kage_render3d"));
        assert_eq!(Scope::of(&changed(&["docs/WORKFLOW.md", "README.md"]), manifests), Scope::Nothing);
        assert_eq!(Scope::Nothing.expand("cargo test {packages}"), None);
        assert_eq!(Scope::Nothing.expand("npm test").as_deref(), Some("npm test"));
        assert_eq!(Scope::of(&changed(&["crates/kage_core/src/a.rs", "Cargo.lock"]), manifests), Scope::Workspace);
        assert_eq!(Scope::Workspace.expand("cargo xtask gate {packages}").as_deref(), Some("cargo xtask gate --workspace"));
        // Le format deviné sur kage échouait à chaque changement de configuration.
        assert_eq!(Scope::Workspace.expand("cargo fmt --check {packages}").as_deref(), Some("cargo fmt --check --all"));
        assert_eq!(Scope::Packages(vec!["a".into()]).expand("cargo fmt --check {packages}").as_deref(), Some("cargo fmt --check -p a"));
        assert_eq!(command_prefix("cargo xtask gate {packages} --full"), "cargo xtask gate");
    }

    #[test]
    fn keeps_the_end_of_long_outputs() {
        let long = format!("{}é fin", "x".repeat(10_000));
        let t = tail(&long);
        assert!(t.starts_with('…') && t.ends_with("é fin") && t.len() <= OUTPUT_TAIL + 4);
        let messy = Checks { build: Some("  ".into()), tests: Some(" cargo test ".into()), format: None, after_merge: Some(" cargo xtask gate --workspace ".into()) };
        let clean = messy.normalized();
        assert_eq!(clean.commands(), vec![(GateKind::Tests, "cargo test")], "après fusion n'est pas une vérification de branche");
        assert_eq!(clean.after_merge.as_deref(), Some("cargo xtask gate --workspace"));
    }
}
