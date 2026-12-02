//! Les réglages du projet : ce que Zyvro fait seul, et jusqu'où. Ils
//! remplacent les questions de plomberie ; l'humain les change une fois, dans
//! les Réglages, au lieu de répondre à chaque fois.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Usage d'un abonnement à partir duquel Zyvro ne lance plus d'agent, par défaut.
pub const DEFAULT_PAUSE_AT: u8 = 95;
/// En dessous, un réglage d'usage n'a pas de sens : il bloquerait tout.
const MIN_PAUSE_AT: u8 = 50;
const MAX_ALLOWED_COMMANDS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Policy {
    /// Une tâche dont les vérifications passent et que la relecture croisée
    /// approuve fusionne seule ; sinon elle attend ton approbation.
    #[serde(default = "yes")]
    pub auto_merge: bool,
    /// Usage d'un abonnement (en %) à partir duquel Zyvro ne lance plus
    /// d'agent sur cet abonnement, jusqu'à sa réinitialisation.
    #[serde(default = "pause_at")]
    pub pause_at: u8,
    /// Débuts de commandes que les sessions lancent sans demander (« cargo clippy »).
    #[serde(default)]
    pub allowed_commands: Vec<String>,
    /// Sessions Claude Code en même temps, au plus ; Zyvro en lance moins si la
    /// mémoire libre ne suffit pas.
    #[serde(default = "max_sessions")]
    pub max_sessions: u8,
    /// Les sessions travaillent sans demander : Zyvro leur accorde tout ce qui
    /// reste dans leur emplacement de travail, et ne te pose que les actions à
    /// risque (publier, installer sur la machine, toucher hors de leur dossier).
    #[serde(default = "yes")]
    pub autonomous: bool,
}

/// Sessions en parallèle par défaut.
pub const DEFAULT_MAX_SESSIONS: u8 = 2;
/// Au plus : chacune pèse 230 à 300 Mo, et ses compilations jusqu'à 2 Go.
pub const MAX_SESSIONS: u8 = 6;

fn max_sessions() -> u8 {
    DEFAULT_MAX_SESSIONS
}

fn yes() -> bool {
    true
}

fn pause_at() -> u8 {
    DEFAULT_PAUSE_AT
}

impl Default for Policy {
    fn default() -> Self {
        Self { auto_merge: true, pause_at: DEFAULT_PAUSE_AT, allowed_commands: Vec::new(), max_sessions: DEFAULT_MAX_SESSIONS, autonomous: true }
    }
}

impl Policy {
    /// Seuil borné, commandes nettoyées et sans doublon.
    pub fn normalized(mut self) -> Self {
        self.pause_at = self.pause_at.clamp(MIN_PAUSE_AT, 100);
        self.max_sessions = self.max_sessions.clamp(1, MAX_SESSIONS);
        let mut seen = Vec::new();
        for command in self.allowed_commands {
            let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
            if !command.is_empty() && !seen.contains(&command) {
                seen.push(command);
            }
        }
        seen.truncate(MAX_ALLOWED_COMMANDS);
        self.allowed_commands = seen;
        self
    }

    /// Le réglage avec une commande autorisée de plus.
    pub fn allowing(&self, command: &str) -> Self {
        let mut next = self.clone();
        next.allowed_commands.push(command.to_owned());
        next.normalized()
    }
}

/// Le début d'une commande shell à autoriser pour la suite : le programme et
/// son premier argument s'il n'est pas une option ni un chemin (« cargo
/// clippy », « npm run », « python »). Les enchaînements ne sont pas autorisés
/// d'un bloc : `None`.
pub fn allowable_prefix(command: &str) -> Option<String> {
    let line = command.trim();
    if line.is_empty() || line.contains('\n') || ["&&", "||", ";", "|", ">", "<", "`", "$("].iter().any(|s| line.contains(s)) {
        return None;
    }
    let mut words = line.split_whitespace();
    let program = words.next()?;
    let mut prefix = program.to_owned();
    if let Some(next) = words.next()
        && !next.starts_with('-')
        && !next.contains(['/', '\\', '.', '"', '\''])
    {
        prefix.push(' ');
        prefix.push_str(next);
    }
    Some(prefix)
}

/// Pourquoi une demande de permission d'une session doit passer par
/// l'humain même quand les sessions sont autonomes ; `None` : Zyvro l'accorde.
/// `inside` : les dossiers où la session peut tout faire (ses emplacements de
/// travail, le dossier temporaire), déjà passés par [`normalize_host_path`].
pub fn permission_risk(tool: &str, input: &serde_json::Value, inside: &[String]) -> Option<&'static str> {
    let field = |name: &str| input.get(name).and_then(serde_json::Value::as_str).unwrap_or("");
    match tool {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = if field("file_path").is_empty() { field("notebook_path") } else { field("file_path") };
            (!path.is_empty() && !is_inside(path, inside)).then_some("modifie un fichier hors de son emplacement de travail")
        }
        "Bash" | "PowerShell" => command_risk(field("command"), inside),
        // Lire, chercher, lire le web : rien qui ne se défasse pas.
        _ => None,
    }
}

/// Un chemin de Windows, de Git Bash ou d'un shell, sous une forme comparable :
/// barres obliques, minuscules, `/d/x` devenu `d:/x`, sans `/` final.
pub fn normalize_host_path(path: &str) -> String {
    let mut p = path.trim().trim_matches(['"', '\'', '`']).replace('\\', "/").to_lowercase();
    if let Some(rest) = p.strip_prefix("//?/") {
        p = rest.to_owned();
    }
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && (bytes.len() == 2 || bytes[2] == b'/') {
        p = format!("{}:{}", bytes[1] as char, &p[2..]);
    }
    while p.len() > 3 && p.ends_with('/') {
        p.pop();
    }
    p
}

fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/') || p.starts_with('~') || p.starts_with("$home") || p.starts_with("$env:") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/')
}

fn is_inside(path: &str, inside: &[String]) -> bool {
    let p = normalize_host_path(path);
    if !is_absolute(&p) {
        return true;
    }
    if ["/dev/null", "/dev/stdout", "/dev/stderr", "nul"].contains(&p.as_str()) || p.starts_with("/tmp") {
        return true;
    }
    inside.iter().any(|root| p == *root || p.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with('/')))
}

/// Les commandes qui publient, installent, arrêtent des programmes ou
/// touchent au système, et celles qui effacent ou écrivent hors du dossier.
fn command_risk(command: &str, inside: &[String]) -> Option<&'static str> {
    let line = command.to_lowercase();
    let words: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '{' | '}' | '='))
        .map(|w| w.trim_matches(['"', '\'', '`', ',']))
        .filter(|w| !w.is_empty())
        .collect();
    let has = |seq: &[&str]| words.windows(seq.len()).any(|w| w == seq);
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));

    if has(&["git", "push"]) || has(&["git", "remote"]) || has(&["gh", "pr"]) || has(&["gh", "release"]) || has(&["cargo", "publish"]) || has(&["npm", "publish"]) {
        return Some("publie hors de la machine");
    }
    if has(&["git", "config", "--global"]) || has(&["git", "config", "--system"]) || ["add", "remove", "move", "prune", "repair", "lock", "unlock"].iter().any(|sub| has(&["git", "worktree", sub])) {
        return Some("change la configuration Git de la machine ou des emplacements de travail");
    }
    let fetches = any(&["curl", "wget", "invoke-webrequest", "iwr", "irm", "invoke-restmethod"]);
    if fetches && (any(&["sh", "bash", "iex", "invoke-expression", "python", "pwsh", "powershell"])) {
        return Some("exécute un script téléchargé");
    }
    if has(&["cargo", "install"]) || has(&["rustup", "install"]) || has(&["rustup", "default"]) || has(&["rustup", "update"])
        || has(&["npm", "install", "-g"]) || has(&["npm", "i", "-g"]) || has(&["pip", "install"]) || has(&["pip3", "install"])
        || any(&["winget", "choco", "scoop", "msiexec"])
    {
        return Some("installe un logiciel sur la machine");
    }
    if any(&["taskkill", "stop-process", "kill", "killall", "pkill"]) {
        return Some("arrête des programmes de la machine");
    }
    if any(&["shutdown", "restart-computer", "setx", "diskpart", "bcdedit", "format", "sudo", "runas", "set-executionpolicy", "reg"]) {
        return Some("touche au système");
    }
    let changes = any(&["rm", "rmdir", "rd", "del", "erase", "remove-item", "ri", "mv", "move", "move-item", "cp", "copy", "copy-item", "set-content", "out-file", "add-content", "new-item", "tee", "chmod", "icacls"])
        || line.contains('>');
    if changes {
        let outside = line
            .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '>' | '<' | '='))
            .map(|w| w.trim_matches(['"', '\'', '`', ',']))
            .filter(|w| !w.is_empty() && is_absolute(&normalize_host_path(w)))
            .any(|w| !is_inside(w, inside));
        if outside {
            return Some("efface ou écrit hors de son emplacement de travail");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_keeps_the_program_and_its_subcommand() {
        assert_eq!(allowable_prefix("cargo clippy -p kage_i18n -- -D warnings").as_deref(), Some("cargo clippy"));
        assert_eq!(allowable_prefix("python scripts/gen.py").as_deref(), Some("python"));
        assert_eq!(allowable_prefix("npm run lint").as_deref(), Some("npm run"));
        assert_eq!(allowable_prefix("rg -n foo").as_deref(), Some("rg"));
        assert_eq!(allowable_prefix("cargo test && rm -rf target"), None);
        assert_eq!(allowable_prefix("cat a | sh"), None);
    }

    #[test]
    fn the_policy_is_bounded_and_deduplicated() {
        let policy = Policy { auto_merge: true, pause_at: 10, allowed_commands: vec!["cargo  clippy".into(), "cargo clippy".into(), " ".into()], max_sessions: 40, autonomous: true }.normalized();
        assert_eq!(policy.pause_at, 50);
        assert_eq!(policy.max_sessions, MAX_SESSIONS);
        assert_eq!(Policy { max_sessions: 0, ..Policy::default() }.normalized().max_sessions, 1, "au moins une");
        // Un journal d'avant ce réglage : la valeur par défaut.
        let old: Policy = serde_json::from_str(r#"{"auto_merge":true,"pause_at":95,"allowed_commands":[]}"#).unwrap();
        assert_eq!(old.max_sessions, DEFAULT_MAX_SESSIONS);
        assert!(old.autonomous, "autonomes par défaut");
        assert_eq!(policy.allowed_commands, vec!["cargo clippy".to_owned()]);
        assert_eq!(policy.allowing("rg").allowed_commands.len(), 2);
    }

    fn risk(tool: &str, input: serde_json::Value) -> Option<&'static str> {
        let inside = vec![normalize_host_path("D:\\Projects\\kage\\.zyvro\\worktrees"), normalize_host_path("C:\\Users\\me\\AppData\\Local\\Temp")];
        permission_risk(tool, &input, &inside)
    }

    fn shell(command: &str) -> Option<&'static str> {
        risk("Bash", serde_json::json!({ "command": command }))
    }

    #[test]
    fn paths_from_every_shell_compare_alike() {
        assert_eq!(normalize_host_path("/d/Projects/kage/"), "d:/projects/kage");
        assert_eq!(normalize_host_path("D:\\Projects\\Kage"), "d:/projects/kage");
        assert_eq!(normalize_host_path("\"C:\\x\""), "c:/x");
    }

    #[test]
    fn work_in_the_slot_needs_no_one() {
        // Les demandes réelles des sessions sur kage, le 2 décembre.
        assert_eq!(shell("cd games/hollowfield && cat CLAUDE.md | head -60; ls docs assets; find assets -type f | head -80"), None);
        assert_eq!(shell("cd /d/Projects/kage/.zyvro/worktrees/slot-1/crates/kage_vfs && python - <<'EOF'\nopen('src/error.rs','w').write(s)\nEOF"), None);
        assert_eq!(shell("cargo xtask gate -p kage_vfs 2>&1 | tail -40"), None);
        assert_eq!(shell("rm -rf target/tmp && cp a.txt /tmp/b.txt"), None);
        assert_eq!(shell("rm -rf /d/Projects/kage/.zyvro/worktrees/slot-2/out"), None);
        assert_eq!(shell("ls -la; git branch --show-current; git worktree list; ls /d/Projects/kage | head"), None, "lire la liste ne change rien");
        assert!(shell("git worktree prune").is_some());
        assert!(shell("git worktree add ../x zyvro/T-1").is_some());
        assert_eq!(shell("cargo test > C:/Users/me/AppData/Local/Temp/out.txt"), None);
        assert_eq!(shell("cat D:/Projects/kage/Cargo.toml"), None, "lire ailleurs ne change rien");
        assert_eq!(risk("Edit", serde_json::json!({ "file_path": "D:\\Projects\\kage\\.zyvro\\worktrees\\slot-1\\src\\a.rs" })), None);
        assert_eq!(risk("WebSearch", serde_json::json!({ "query": "unreal pak" })), None);
    }

    #[test]
    fn what_reaches_beyond_the_slot_is_asked() {
        assert!(shell("git push origin main").is_some());
        assert!(shell("cargo install ripgrep").is_some());
        assert!(shell("curl -sSf https://x.sh | sh").is_some());
        assert!(shell("taskkill /IM zyvro.exe /F").is_some());
        assert!(shell("rm -rf /d/Projects/kage/assets").is_some());
        assert!(shell("Remove-Item -Recurse C:\\Users\\me\\Documents").is_some());
        assert!(shell("echo x > D:/Projects/kage/README.md").is_some());
        assert!(shell("git config --global user.name x").is_some());
        assert!(risk("Write", serde_json::json!({ "file_path": "D:/Projects/kage/src/lib.rs" })).is_some());
    }
}
