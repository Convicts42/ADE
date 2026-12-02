//! Le savoir du projet : tes décisions et ce que les agents ont appris,
//! conservés pour ceux qui viennent après.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{DecisionId, KnowledgeId, TaskId};
use crate::text::fold;

/// Longueur maximale de la carte du projet : elle est donnée à chaque
/// lancement d'agent, elle doit rester courte (environ 1 500 jetons).
pub const MAP_MAX_CHARS: usize = 6_000;

/// La carte du projet : où vivent les choses, comment on construit et teste,
/// les conventions qui comptent. Donnée d'office au manager et aux sessions,
/// pour qu'ils n'aient pas à réexplorer le dépôt à chaque fois ; tenue à jour
/// par les agents quand ce qu'elle décrit change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectMap {
    pub text: String,
    pub by: Actor,
    pub at: u64,
    /// Ce qui a changé dans cette version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Numéro de version, à partir de 1.
    pub version: u32,
}

impl ProjectMap {
    /// Il reste de la place pour y ajouter quelques lignes.
    pub fn has_room(&self) -> bool {
        self.text.chars().count() < MAP_MAX_CHARS * 4 / 5
    }

    /// Les zones du dépôt (deux premiers niveaux d'un chemin : « crates/kage_vfs »)
    /// que ces chemins touchent et dont la carte ne dit rien, ni par leur
    /// chemin ni par leur nom. Les fichiers à la racine ne comptent pas.
    pub fn unmapped(&self, touches: &[String]) -> Vec<String> {
        let text = fold(&self.text.replace('\\', "/"));
        let mut missing: Vec<String> = Vec::new();
        for path in touches {
            let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
            if parts.len() < 2 {
                continue;
            }
            let area = format!("{}/{}", parts[0], parts[1]);
            let name = fold(parts[1]);
            let named = text.contains(&fold(&area)) || text.contains(&name) || text.contains(&fold(path));
            if !named && !missing.contains(&area) {
                missing.push(area);
            }
        }
        missing
    }
}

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

/// Une entrée devenue fausse ou inutile : elle ne sert plus aux agents, mais
/// reste lisible avec sa raison.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Retirement {
    pub reason: String,
    /// L'entrée qui la remplace, s'il y en a une.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<KnowledgeId>,
    pub by: Actor,
    pub at: u64,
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
    /// La tâche pendant laquelle un agent l'a apprise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Nombre de révisions depuis l'enregistrement.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revisions: u32,
    /// Dernière révision : qui, quand, pourquoi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised: Option<(Actor, u64, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retirement>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Knowledge {
    pub fn new(id: KnowledgeId, kind: KnowledgeKind, title: String, body: String, by: Actor, at: u64) -> Self {
        Self { id, kind, title, body, tags: Vec::new(), source: None, by, at, task: None, revisions: 0, revised: None, retired: None }
    }

    pub fn is_active(&self) -> bool {
        self.retired.is_none()
    }

    /// Les décisions de l'humain, et ce qu'il a écrit lui-même, ne sont
    /// changées que par lui.
    pub fn belongs_to_human(&self) -> bool {
        self.kind == KnowledgeKind::Decision || self.by == Actor::Human
    }

    /// Dernier moment où l'entrée a été écrite ou révisée.
    pub fn touched_at(&self) -> u64 {
        self.revised.as_ref().map_or(self.at, |(_, at, _)| *at)
    }
}

// ---------------------------------------------------------------- recherche

/// Mots trop courants pour dire de quoi parle une entrée.
const STOPWORDS: &[&str] = &[
    "les", "des", "une", "est", "sont", "pour", "par", "sur", "dans", "avec", "sans", "que", "qui", "quoi", "dont", "pas",
    "plus", "moins", "tout", "tous", "toute", "cette", "ces", "cet", "son", "ses", "leur", "leurs", "aux", "ont", "fait",
    "faire", "comme", "mais", "donc", "car", "entre", "vers", "chez", "elle", "il", "ils", "nous", "vous", "the", "and",
    "for", "with", "from", "that", "this", "are", "was", "not", "but", "all", "any", "can", "has", "have", "into",
];

/// Les termes d'un texte : sans accents ni casse, sans mots vides, au
/// singulier approximatif (« tests » → « test »).
pub fn terms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !STOPWORDS.contains(w))
        .map(|w| {
            let n = w.chars().count();
            if n > 4 && (w.ends_with('s') || w.ends_with('x')) { w[..w.len() - 1].to_owned() } else { w.to_owned() }
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Deux termes désignent la même chose : égaux, ou l'un prolonge l'autre
/// (« config » et « configuration »), à partir de quatre lettres.
pub(crate) fn same_term(a: &str, b: &str) -> bool {
    a == b || (a.len() >= 4 && b.starts_with(a)) || (b.len() >= 4 && a.starts_with(b))
}

impl Knowledge {
    /// Pertinence pour des termes de recherche. D'abord le nombre de termes
    /// trouvés (dix points chacun), puis où : 3 dans le titre, 2 dans les
    /// étiquettes, 1 dans le texte ; une décision de l'humain qui répond
    /// compte un point de plus. 0 : sans rapport.
    pub fn score(&self, query: &[String]) -> u32 {
        let title = terms(&self.title);
        let tags = terms(&self.tags.join(" "));
        let body = terms(&self.body);
        let hit = |set: &[String], q: &str| set.iter().any(|t| same_term(t, q));
        let weights: Vec<u32> = query
            .iter()
            .map(|q| {
                if hit(&title, q) {
                    3
                } else if hit(&tags, q) {
                    2
                } else if hit(&body, q) {
                    1
                } else {
                    0
                }
            })
            .filter(|w| *w > 0)
            .collect();
        if weights.is_empty() {
            return 0;
        }
        let score = weights.len() as u32 * 10 + weights.iter().sum::<u32>();
        if self.kind == KnowledgeKind::Decision { score + 1 } else { score }
    }

    /// Termes de la requête trouvés dans l'entrée (le score divisé par dix).
    pub fn matched(score: u32) -> u32 {
        score / 10
    }
}

/// Les entrées les plus pertinentes pour `query`, les mieux classées d'abord
/// (à égalité, les plus récentes). Sans requête : les plus récentes. Les
/// entrées retirées n'y sont que si on les demande.
pub fn search<'a>(entries: &'a [Knowledge], query: &str, min_score: u32, limit: usize, include_retired: bool) -> Vec<(&'a Knowledge, u32)> {
    let q = terms(query);
    let mut found: Vec<(&Knowledge, u32)> = entries
        .iter()
        .filter(|k| include_retired || k.is_active())
        .map(|k| (k, if q.is_empty() { 0 } else { k.score(&q) }))
        .filter(|(_, s)| q.is_empty() || *s >= min_score.max(1))
        .collect();
    found.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(b.touched_at().cmp(&a.touched_at())));
    found.truncate(limit);
    found
}

/// Une entrée active dont le titre dit la même chose : on la complète plutôt
/// que d'en créer une deuxième.
pub fn duplicate_of<'a>(entries: &'a [Knowledge], title: &str) -> Option<&'a Knowledge> {
    let new = terms(title);
    if new.is_empty() {
        return None;
    }
    entries.iter().filter(|k| k.is_active()).find(|k| {
        let old = terms(&k.title);
        let common = new.iter().filter(|t| old.iter().any(|o| same_term(o, t))).count();
        let union = new.len() + old.len() - common;
        union > 0 && common * 4 >= union * 3
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u32, kind: KnowledgeKind, title: &str, body: &str, tags: &[&str], at: u64) -> Knowledge {
        let mut k = Knowledge::new(KnowledgeId(id), kind, title.into(), body.into(), Actor::Agent("t-1".into()), at);
        k.tags = tags.iter().map(|t| (*t).to_owned()).collect();
        k
    }

    /// Les requêtes réelles des agents, relevées dans les journaux d'essai, qui
    /// ne trouvaient rien quand tous les mots devaient apparaître.
    #[test]
    fn real_agent_queries_now_find_what_exists() {
        let entries = vec![
            entry(1, KnowledgeKind::Fact, "Dépôt sans build ni tests ; fichiers .md à la racine", "Le dépôt ne contient que des fichiers Markdown à la racine (README, HELLO, DATE).", &["build", "tests", "structure"], 10),
            entry(2, KnowledgeKind::Fact, "core.autocrlf=true : LF converti en CRLF au checkout", "Git avertit que LF sera remplacé par CRLF ; le blob commité garde LF.", &["git", "crlf", "windows"], 20),
            entry(3, KnowledgeKind::Decision, "Langue des fichiers de documentation", "Réponse : en français.", &[], 30),
        ];
        let best = |q: &str| search(&entries, q, 1, 5, false).first().map(|(k, _)| k.id.0);
        assert_eq!(best("NOTES accueil bienvenue conventions dépôt README agents"), Some(1));
        assert_eq!(best("VERSIONS git version fin de ligne"), Some(2));
        assert_eq!(best("fichier markdown convention"), Some(1));
        assert_eq!(best("documentation en anglais ou en français ?"), Some(3));
        assert_eq!(best("serveur graphql"), None);
        // Sans requête : les plus récentes.
        assert_eq!(search(&entries, "", 1, 2, false).iter().map(|(k, _)| k.id.0).collect::<Vec<_>>(), vec![3, 2]);
    }

    #[test]
    fn retired_entries_leave_the_results_and_duplicates_are_spotted() {
        let mut entries = vec![
            entry(1, KnowledgeKind::Fact, "Dépôt sans build ni tests", "Rien à construire.", &[], 10),
            entry(2, KnowledgeKind::Convention, "Tests unitaires dans le module concerné", "#[cfg(test)] mod tests.", &[], 20),
        ];
        assert_eq!(duplicate_of(&entries, "Dépôt sans tests ni build").map(|k| k.id.0), Some(1));
        assert_eq!(duplicate_of(&entries, "Le dépôt a maintenant un npm test"), None);
        entries[0].retired = Some(Retirement { reason: "npm test existe".into(), replaced_by: None, by: Actor::Manager, at: 30 });
        assert!(search(&entries, "build tests", 1, 5, false).iter().all(|(k, _)| k.id.0 != 1));
        assert!(search(&entries, "build tests", 1, 5, true).iter().any(|(k, _)| k.id.0 == 1));
        assert_eq!(duplicate_of(&entries, "Dépôt sans tests ni build"), None, "une entrée retirée ne bloque plus");
        assert_eq!(terms("Les tests, les FICHIERS et la config"), vec!["config", "fichier", "test"]);
    }
}
