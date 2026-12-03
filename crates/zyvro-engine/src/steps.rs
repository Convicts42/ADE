//! Ce que fait un agent en ce moment, lu dans son flux : chaque outil qu'il
//! appelle devient une ligne courte, en français, pour le suivi en direct.
//! Rien n'est écrit dans le journal : les étapes vivent en mémoire, le temps
//! du lancement (le flux complet reste dans le journal de l'agent).

use serde_json::Value;

/// Étapes gardées par agent en cours.
pub const STEPS_KEPT: usize = 30;
const STEP_CHARS: usize = 140;

/// Une étape d'un agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub at: u64,
    pub text: String,
}

/// Les étapes d'un message de Claude Code (`assistant`) : ses appels d'outils,
/// et ce qu'il dit faire.
pub fn claude_steps(message: &Value) -> Vec<String> {
    let Some(blocks) = message["content"].as_array() else { return Vec::new() };
    blocks
        .iter()
        .filter_map(|b| match b["type"].as_str() {
            Some("tool_use") => tool_step(b["name"].as_str().unwrap_or(""), &b["input"]),
            Some("text") => said(b["text"].as_str().unwrap_or("")),
            _ => None,
        })
        .collect()
}

/// L'étape d'un événement de `codex exec --json` : commande lancée, outil
/// Atlas Editor appelé, ou ce que l'agent annonce.
pub fn codex_step(event: &Value) -> Option<String> {
    let item = &event["item"];
    match (event["type"].as_str(), item["type"].as_str()) {
        (Some("item.started"), Some("command_execution")) => {
            Some(format!("Lance {}", clip(&one_line(&unwrap_shell(item["command"].as_str().unwrap_or(""))), 100)))
        }
        (Some("item.started"), Some("mcp_tool_call")) => zyvro_step(item["tool"].as_str().unwrap_or(""), &item["arguments"]),
        (Some("item.completed"), Some("agent_message")) => said(item["text"].as_str().unwrap_or("")),
        _ => None,
    }
}

/// Une ligne de ce que l'agent dit, quand il annonce ce qu'il fait.
pub fn said(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(format!("« {} »", clip(line.trim_start_matches(['#', '*', ' ']), STEP_CHARS - 4)))
}

fn tool_step(name: &str, input: &Value) -> Option<String> {
    let field = |k: &str| input[k].as_str().unwrap_or("");
    let step = match name {
        "Read" => format!("Lit {}", short_path(field("file_path"))),
        "Edit" | "MultiEdit" => format!("Modifie {}", short_path(field("file_path"))),
        "Write" => format!("Écrit {}", short_path(field("file_path"))),
        "NotebookEdit" => format!("Modifie {}", short_path(field("notebook_path"))),
        "Glob" => format!("Cherche les fichiers {}", field("pattern")),
        "Grep" => {
            let place = input["path"].as_str().map(|p| format!(" dans {}", short_path(p))).unwrap_or_default();
            format!("Cherche « {} »{place}", clip(field("pattern"), 60))
        }
        "Bash" | "PowerShell" => {
            let command = field("command");
            match input["description"].as_str().filter(|d| !d.trim().is_empty()) {
                Some(d) => format!("{} · {}", d.trim(), clip(&one_line(command), 60)),
                None => format!("Lance {}", clip(&one_line(command), 100)),
            }
        }
        "WebSearch" => format!("Cherche sur le web « {} »", clip(field("query"), 80)),
        "WebFetch" => format!("Lit {}", field("url")),
        "TodoWrite" => {
            let todos = input["todos"].as_array()?;
            let now = todos.iter().find(|t| t["status"] == "in_progress")?;
            let done = todos.iter().filter(|t| t["status"] == "completed").count();
            let text = now["activeForm"].as_str().or_else(|| now["content"].as_str())?;
            format!("Étape {}/{} : {text}", done + 1, todos.len())
        }
        "Task" | "Agent" => format!("Confie à un sous-agent : {}", field("description")),
        "ToolSearch" => return None,
        other => match other.strip_prefix("mcp__zyvro__") {
            Some(tool) => return zyvro_step(tool, input),
            None => format!("Utilise {other}"),
        },
    };
    Some(clip(&step, STEP_CHARS))
}

/// Les outils d'Atlas Editor qui disent quelque chose au suivi ; les comptes rendus
/// (`zyvro_task_update`) sont déjà montrés tels quels.
fn zyvro_step(tool: &str, args: &Value) -> Option<String> {
    let field = |k: &str| args[k].as_str().unwrap_or("");
    let step = match tool {
        "zyvro_knowledge_search" => format!("Cherche dans le savoir « {} »", clip(field("query"), 60)),
        "zyvro_knowledge_record" => format!("Note pour les suivants : {}", field("title")),
        "zyvro_knowledge_update" | "zyvro_knowledge_retire" => "Corrige le savoir du projet".to_owned(),
        "zyvro_project_map" => "Lit la carte du projet".to_owned(),
        "zyvro_project_map_update" => "Met à jour la carte du projet".to_owned(),
        "zyvro_plan_commit" => "Écrit le plan".to_owned(),
        "zyvro_intent_update" if !field("title").is_empty() => format!("Nomme l’intention « {} »", field("title").trim()),
        "zyvro_ask_human" => format!("Te pose une question : {}", field("title")),
        "zyvro_review_submit" => format!("Rend sa relecture : {}", field("verdict")),
        "zyvro_tasks_list" | "zyvro_task_get" | "zyvro_intents_list" | "zyvro_intent_get" => "Relit l’état des tâches".to_owned(),
        _ => return None,
    };
    Some(clip(&step, STEP_CHARS))
}

/// Un chemin, sans ce qui précède le dépôt : `…/.zyvro/worktrees/slot-1/crates/x`
/// devient `crates/x`.
fn short_path(path: &str) -> String {
    let p = path.replace('\\', "/");
    let lower = p.to_lowercase();
    if let Some(at) = lower.find("/.zyvro/worktrees/") {
        let rest = &p[at + "/.zyvro/worktrees/".len()..];
        return rest.split_once('/').map_or(rest, |(_, r)| r).to_owned();
    }
    p
}

/// La commande d'un `powershell.exe -Command "…"` (ce que Codex lance), sans
/// le `cd … &&` de tête.
fn unwrap_shell(command: &str) -> String {
    let lower = command.to_lowercase();
    match lower.find("-command ") {
        Some(at) if lower[..at].contains("powershell") || lower[..at].contains("pwsh") => {
            command[at + "-command ".len()..].trim().trim_matches('"').replace("\\\"", "\"")
        }
        _ => command.to_owned(),
    }
}

fn one_line(command: &str) -> String {
    let first = command.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let first = if first.starts_with("cd ") {
        first.split_once("&&").map_or(first, |(_, rest)| rest.trim())
    } else {
        first
    };
    let more = command.lines().filter(|l| !l.trim().is_empty()).count() > 1;
    if more { format!("{first} …") } else { first.to_owned() }
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max { text.to_owned() } else { text.chars().take(max - 1).collect::<String>() + "…" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_tool_calls_read_as_steps() {
        let message = json!({ "content": [
            { "type": "text", "text": "Je lis d'abord le module.\nPuis…" },
            { "type": "tool_use", "name": "Read", "input": { "file_path": "D:\\Projects\\kage\\.zyvro\\worktrees\\slot-1\\crates\\kage_vfs\\src\\vfs.rs" } },
            { "type": "tool_use", "name": "Bash", "input": { "command": "cd crates/kage_vfs && cargo xtask gate -p kage_vfs 2>&1 | tail -40" } },
            { "type": "tool_use", "name": "TodoWrite", "input": { "todos": [
                { "content": "Lire", "status": "completed" },
                { "content": "Écrire les tests", "activeForm": "Écrit les tests", "status": "in_progress" },
                { "content": "Committer", "status": "pending" }
            ] } },
            { "type": "tool_use", "name": "mcp__zyvro__zyvro_task_update", "input": { "task": "T-1" } },
            { "type": "tool_use", "name": "mcp__zyvro__zyvro_knowledge_search", "input": { "query": "vfs mounts" } }
        ] });
        assert_eq!(
            claude_steps(&message),
            vec![
                "« Je lis d'abord le module. »".to_owned(),
                "Lit crates/kage_vfs/src/vfs.rs".into(),
                "Lance cargo xtask gate -p kage_vfs 2>&1 | tail -40".into(),
                "Étape 2/3 : Écrit les tests".into(),
                "Cherche dans le savoir « vfs mounts »".into(),
            ]
        );
    }

    #[test]
    fn codex_commands_lose_their_powershell_wrapper() {
        let event = json!({ "type": "item.started", "item": { "type": "command_execution",
            "command": "\"C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -Command \"rg -n \\\"fn list\\\" crates/kage_vfs\"" } });
        assert_eq!(codex_step(&event).as_deref(), Some("Lance rg -n \"fn list\" crates/kage_vfs"));
        let said = json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "Je vérifie le diff." } });
        assert_eq!(codex_step(&said).as_deref(), Some("« Je vérifie le diff. »"));
        assert_eq!(codex_step(&json!({ "type": "turn.started" })), None);
    }
}
