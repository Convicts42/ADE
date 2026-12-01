//! La relecture croisée : avant que l'humain relise une tâche, un second
//! agent (d'un autre modèle que la session qui l'a faite) vérifie le travail.
//! S'il trouve de vrais problèmes, la session reprend avec ses remarques sans
//! déranger l'humain ; au-delà de quelques tours, l'humain tranche.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Tours de relecture au plus avant que l'humain tranche.
pub const MAX_REVIEW_ROUNDS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Rien de bloquant : l'humain peut relire.
    Approve,
    /// Quelque chose doit être corrigé avant l'humain.
    Changes,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Approve => "Approuvée",
            Verdict::Changes => "Changements demandés",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Empêche d'accepter la tâche.
    Blocking,
    #[default]
    Major,
    Minor,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Blocking => "bloquant",
            Severity::Major => "important",
            Severity::Minor => "mineur",
        }
    }
}

/// Un point précis de la relecture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// Fichier concerné, relatif à la racine du dépôt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default)]
    pub severity: Severity,
    /// Ce qui ne va pas et ce qu'il faut faire.
    pub text: String,
}

impl Finding {
    /// « NOTES.md:2 (bloquant) : … »
    pub fn line_text(&self) -> String {
        let place = match (&self.file, self.line) {
            (Some(file), Some(line)) => format!("{file}:{line} "),
            (Some(file), None) => format!("{file} "),
            _ => String::new(),
        };
        format!("{place}({}) : {}", self.severity.label(), self.text)
    }
}

/// Une relecture rendue par un agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentReview {
    /// Le relecteur (« relecture-t-5 »).
    pub by: String,
    pub verdict: Verdict,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    pub at: u64,
}

impl AgentReview {
    /// Ce que la session reçoit pour reprendre son travail.
    pub fn feedback(&self) -> String {
        let mut text = self.summary.trim().to_owned();
        for f in &self.findings {
            text.push_str("\n- ");
            text.push_str(&f.line_text());
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_lists_the_findings() {
        let review = AgentReview {
            by: "relecture-t-5".into(),
            verdict: Verdict::Changes,
            summary: "Le brief demande une seule ligne.".into(),
            findings: vec![
                Finding { file: Some("NOTES.md".into()), line: Some(2), severity: Severity::Blocking, text: "Ligne en trop.".into() },
                Finding { file: None, line: None, severity: Severity::Minor, text: "Message de commit vague.".into() },
            ],
            at: 1,
        };
        assert_eq!(
            review.feedback(),
            "Le brief demande une seule ligne.\n- NOTES.md:2 (bloquant) : Ligne en trop.\n- (mineur) : Message de commit vague."
        );
        let parsed: Finding = serde_json::from_str(r#"{"text":"x"}"#).unwrap();
        assert_eq!(parsed.severity, Severity::Major);
    }
}
