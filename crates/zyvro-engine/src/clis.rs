//! Les outils qu'Atlas Editor pilote (Claude Code, Codex, Git) : sont-ils là ?
//! Vérifié au démarrage, pour dire tout de suite ce qui manque et comment
//! l'installer, au lieu d'une suite d'échecs aux messages d'erreur du système.

use std::path::Path;
use std::process::{Command, Stdio};

use zyvro_core::cost::Provider;

/// Ce qui manque pour qu'un outil réponde : `None` s'il répond à `--version`.
pub fn missing(program: &str) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console.
        cmd.creation_flags(0x0800_0000);
    }
    match cmd.status() {
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(format!("« {program} » est introuvable (ni installé, ni dans le PATH)")),
        Err(e) => Some(format!("« {program} » ne se lance pas : {e}")),
    }
}

/// Comment installer et connecter l'outil d'un fournisseur.
pub fn install_hint(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Installe Claude Code (npm install -g @anthropic-ai/claude-code), puis lance « claude » dans un shell pour te connecter.",
        Provider::Codex => "Installe Codex (npm install -g @openai/codex), puis « codex login » dans un shell ; ou prends Claude comme manager et relecteur dans les Réglages.",
    }
}

/// Un agent qui échoue parce que son outil n'est pas connecté à son compte :
/// la phrase qui dit quoi faire, si on reconnaît le message.
pub fn login_hint(provider: Provider, text: &str) -> Option<String> {
    let t = text.to_lowercase();
    let signs = ["/login", "not logged in", "please log in", "please login", "invalid api key", "authentication", "unauthorized", "401", "codex login", "not authenticated"];
    signs.iter().any(|s| t.contains(s)).then(|| match provider {
        Provider::Claude => "Claude Code n’est pas connecté à ton compte : ouvre un shell (Ctrl+`), lance « claude », puis « /login ».".to_owned(),
        Provider::Codex => "Codex n’est pas connecté à ton compte : ouvre un shell (Ctrl+`) et lance « codex login ».".to_owned(),
    })
}

/// Les dernières lignes non vides du journal d'erreurs d'un agent, quand il
/// s'est arrêté sans rien dire d'autre.
pub fn err_tail(log: &Path, lines: usize) -> Option<String> {
    let text = std::fs::read_to_string(log.with_extension("err.log")).ok()?;
    let kept: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    let tail = kept[kept.len().saturating_sub(lines)..].join("\n");
    (!tail.is_empty()).then_some(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_outil_absent_se_dit_en_francais() {
        let why = missing("zyvro-outil-qui-n-existe-pas").expect("absent");
        assert!(why.contains("introuvable"), "{why}");
    }

    #[test]
    fn une_connexion_manquante_se_reconnait() {
        assert!(login_hint(Provider::Claude, "Invalid API key · Please run /login").unwrap().contains("/login"));
        assert!(login_hint(Provider::Codex, "Error: not logged in. Run codex login").unwrap().contains("codex login"));
        assert!(login_hint(Provider::Claude, "cargo test a échoué").is_none());
    }

    #[test]
    fn la_fin_du_journal_d_erreurs_se_lit() {
        let dir = std::env::temp_dir().join(format!("zyvro-err-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("T-1.jsonl");
        std::fs::write(dir.join("T-1.err.log"), "début\n\nligne 2\nligne 3\n\n").unwrap();
        assert_eq!(err_tail(&log, 2).as_deref(), Some("ligne 2\nligne 3"));
        assert_eq!(err_tail(&dir.join("absent.jsonl"), 2), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
