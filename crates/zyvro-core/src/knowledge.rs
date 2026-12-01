//! Le savoir du projet : tes décisions et ce que les agents ont appris,
//! conservés pour ceux qui viennent après.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{DecisionId, KnowledgeId};
use crate::text::fold;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeKind {
    /// Un choix tranché par l'humain.
    Decision,
    /// Une règle à suivre dans ce projet.
    Convention,
    /// Un fait établi sur le code ou l'environnement.
    Fact,
    /// Une leçon tirée d'un échec.
    Lesson,
}

impl KnowledgeKind {
    pub fn label(self) -> &'static str {
        match self {
            KnowledgeKind::Decision => "Décision",
            KnowledgeKind::Convention => "Convention",
            KnowledgeKind::Fact => "Fait",
            KnowledgeKind::Lesson => "Leçon",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knowledge {
    pub id: KnowledgeId,
    pub kind: KnowledgeKind,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// La décision d'où vient cette entrée.
    #[serde(default)]
    pub source: Option<DecisionId>,
    pub by: Actor,
    pub at: u64,
}

impl Knowledge {
    /// Chaque mot de la requête doit apparaître (titre, texte ou étiquettes),
    /// sans tenir compte des accents.
    pub fn matches(&self, words: &[String]) -> bool {
        let haystack = fold(&format!("{} {} {}", self.title, self.body, self.tags.join(" ")));
        words.iter().all(|w| haystack.contains(w.as_str()))
    }
}
