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
}

fn yes() -> bool {
    true
}

fn pause_at() -> u8 {
    DEFAULT_PAUSE_AT
}

impl Default for Policy {
    fn default() -> Self {
        Self { auto_merge: true, pause_at: DEFAULT_PAUSE_AT, allowed_commands: Vec::new() }
    }
}

impl Policy {
    /// Seuil borné, commandes nettoyées et sans doublon.
    pub fn normalized(mut self) -> Self {
        self.pause_at = self.pause_at.clamp(MIN_PAUSE_AT, 100);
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
        let policy = Policy { auto_merge: true, pause_at: 10, allowed_commands: vec!["cargo  clippy".into(), "cargo clippy".into(), " ".into()] }.normalized();
        assert_eq!(policy.pause_at, 50);
        assert_eq!(policy.allowed_commands, vec!["cargo clippy".to_owned()]);
        assert_eq!(policy.allowing("rg").allowed_commands.len(), 2);
    }
}
