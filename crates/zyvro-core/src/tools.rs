//! Les outils : les opérations du cœur, typées et appelables par un agent
//! (via MCP) comme par l'interface. « Ce que voit l'humain, un agent sait le
//! faire » : l'interface n'invente rien qu'elle seule saurait faire.
//!
//! [`execute`] est pur : il lit l'état, valide, et renvoie les événements à
//! ajouter au journal avec la réponse de l'outil. Le moteur s'occupe du disque.

use std::collections::{HashMap, HashSet};
use std::fmt;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::actor::Actor;
use crate::budget::IntentBudget;
use crate::checks::Checks;
use crate::decision::{ALWAYS, Choice, Decision, DecisionAction, DecisionKind, Fact, Resolution};
use crate::event::{EventKind, TaskPatch};
use crate::ids::{DecisionId, IntentId, KnowledgeId, MilestoneId, TaskId};
use crate::knowledge::{self as kn, Knowledge, KnowledgeKind, MAP_MAX_CHARS, ProjectMap, Retirement};
use crate::policy::allowable_prefix;
use crate::review::{AgentReview, Finding, Verdict};
use crate::roadmap::{
    self as rm, CRITERION_MAX_CHARS, Criterion, CriterionCheck, EVIDENCE_MAX_CHARS, GOAL_MAX_CHARS, Horizon, MAX_CRITERIA, Milestone, MilestoneStatus,
    PROGRESS_MAX_CHARS, SCOPE_MAX_CHARS, TITLE_MAX_CHARS,
};
use crate::state::ProjectState;

use crate::work::{Flag, GateKind, GateState, Intent, IntentStatus, Lane, Message, Role, Stage, Task, clean_name};

pub const INTENT_SUBMIT: &str = "zyvro_intent_submit";
pub const INTENTS_LIST: &str = "zyvro_intents_list";
pub const INTENT_UPDATE: &str = "zyvro_intent_update";
pub const INTENT_MESSAGE: &str = "zyvro_intent_message";
pub const POLICY_SET: &str = "zyvro_policy_set";
pub const INTENT_BUDGET: &str = "zyvro_intent_budget";
pub const PLAN_COMMIT: &str = "zyvro_plan_commit";
pub const PLAN_LAUNCH: &str = "zyvro_plan_launch";
pub const TASK_UPDATE: &str = "zyvro_task_update";
pub const TASKS_LIST: &str = "zyvro_tasks_list";
pub const ASK_HUMAN: &str = "zyvro_ask_human";
pub const DECISION_RESOLVE: &str = "zyvro_decision_resolve";
pub const DECISION_GET: &str = "zyvro_decision_get";
pub const DECISION_WAIT: &str = "zyvro_decision_wait";
pub const KNOWLEDGE_RECORD: &str = "zyvro_knowledge_record";
pub const KNOWLEDGE_SEARCH: &str = "zyvro_knowledge_search";
pub const PROJECT_STATUS: &str = "zyvro_project_status";
pub const COSTS: &str = "zyvro_costs";
pub const REPORT: &str = "zyvro_report";
pub const AUTOPILOT: &str = "zyvro_autopilot";
pub const REVIEW_SUBMIT: &str = "zyvro_review_submit";
pub const CHECKS_SET: &str = "zyvro_checks_set";
pub const PROJECT_MAP: &str = "zyvro_project_map";
pub const KNOWLEDGE_UPDATE: &str = "zyvro_knowledge_update";
pub const KNOWLEDGE_RETIRE: &str = "zyvro_knowledge_retire";
pub const PROJECT_MAP_UPDATE: &str = "zyvro_project_map_update";
pub const ROADMAP: &str = "zyvro_roadmap";
pub const ROADMAP_ADD: &str = "zyvro_roadmap_add";
pub const ROADMAP_UPDATE: &str = "zyvro_roadmap_update";
/// Outil de permission des sessions Claude Code (`--permission-prompt-tool`).
/// Exécuté par le moteur, car il attend la réponse de l'humain.
pub const PERMISSION_REQUEST: &str = "zyvro_permission_request";

/// La réponse que seul Atlas Editor peut donner, à n'importe quelle décision : elle
/// est devenue sans objet (remplacée, abandonnée, réinitialisée).
pub const EXPIRED: &str = "expired";

/// Limites qui gardent les réponses courtes (et le contexte des agents léger).
const MAX_PLAN_TASKS: usize = 60;
/// En dessous, un budget en jetons a sûrement été écrit en milliers.
const MIN_TOKEN_BUDGET: u64 = 20_000;
const DEFAULT_SEARCH_LIMIT: usize = 10;

// ---------------------------------------------------------------- entrées

/// Donner une intention : un objectif en langage courant.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IntentSubmit {
    /// L'intention, en une ou quelques phrases.
    pub text: String,
    /// Facultatif : l'étape de la feuille de route qu'elle fait avancer (« R-3 »).
    #[serde(default)]
    pub milestone: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct IntentsList {
    /// Filtre facultatif sur le statut.
    #[serde(default)]
    pub status: Option<IntentStatus>,
}

/// Changer le statut d'une intention (close, abandonnée, rouverte), son
/// titre, ou les deux.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IntentUpdate {
    /// L'intention (« I-3 »).
    pub intent: String,
    /// Le nouveau statut ; absent, il ne change pas.
    #[serde(default)]
    pub status: Option<IntentStatus>,
    /// Le nouveau titre : 3 à 6 mots, 60 caractères au plus, sans point final ;
    /// absent, il ne change pas. Le manager ne remplace pas un titre donné par l'humain.
    #[serde(default)]
    pub title: Option<String>,
    /// L'étape de la feuille de route qu'elle fait avancer (« R-3 ») ; « » la
    /// détache ; absent, rien ne change.
    #[serde(default)]
    pub milestone: Option<String>,
}

/// Écrire dans le fil d'une intention.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IntentMessageInput {
    /// L'intention (« I-3 »).
    pub intent: String,
    pub text: String,
    /// Facultatif : un titre court pour l'intention (3 à 6 mots, sans point
    /// final). Appliqué si elle n'en a pas encore, ou si c'est le manager qui
    /// l'avait nommée ; un titre donné par l'humain reste.
    #[serde(default)]
    pub title: Option<String>,
}

/// Changer les réglages du projet ; les champs absents ne changent pas.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PolicySet {
    /// Les tâches vérifiées et approuvées par la relecture croisée fusionnent seules.
    #[serde(default)]
    pub auto_merge: Option<bool>,
    /// Usage d'un abonnement (en %, de 50 à 100) à partir duquel Atlas Editor ne lance plus d'agent dessus.
    #[serde(default)]
    pub pause_at: Option<u8>,
    /// Débuts de commandes que les sessions lancent sans demander ; remplace la liste.
    #[serde(default)]
    pub allowed_commands: Option<Vec<String>>,
    /// Sessions Claude Code en même temps, au plus (de 1 à 6).
    #[serde(default)]
    pub max_sessions: Option<u8>,
    /// Les sessions travaillent sans demander ; seules les actions à risque attendent l'humain.
    #[serde(default)]
    pub autonomous: Option<bool>,
    /// Une intention déjà lancée : les plans suivants du manager partent seuls.
    #[serde(default)]
    pub chain_plans: Option<bool>,
    /// Quand rien n'est en cours, ouvrir seul l'intention de la prochaine étape « Maintenant » de la feuille de route.
    #[serde(default)]
    pub chain_roadmap: Option<bool>,
    /// Pousser la branche du projet vers son amont quand une intention est prête, et suivre la CI.
    #[serde(default)]
    pub publish: Option<bool>,
    /// L'agent manager : « codex » ou « claude ».
    #[serde(default)]
    pub manager: Option<crate::cost::Provider>,
    /// L'agent de la relecture croisée : « codex » ou « claude ».
    #[serde(default)]
    pub reviewer: Option<crate::cost::Provider>,
    /// Le modèle le plus capable qu'une session peut prendre.
    #[serde(default)]
    pub max_model: Option<crate::models::ModelTier>,
    /// L'effort le plus poussé qu'un agent peut prendre.
    #[serde(default)]
    pub max_effort: Option<crate::models::Effort>,
    /// Plafond donné à chaque nouvelle intention, en % de la semaine Claude (0 : sans plafond).
    #[serde(default)]
    pub intent_cap: Option<u8>,
    /// Suspendre (true) ou reprendre (false) le lancement des agents.
    #[serde(default)]
    pub paused: Option<bool>,
}

/// Lancer ou arrêter le pilote automatique.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AutopilotInput {
    /// « start » ou « stop ».
    pub action: String,
    /// Au départ : ce qu'il peut consommer en tout, en % de la semaine Claude (1 à 50).
    #[serde(default)]
    pub budget: Option<u8>,
    /// Au départ, facultatif : l'heure d'arrêt, en millisecondes Unix.
    #[serde(default)]
    pub until: Option<u64>,
    /// À l'arrêt : pourquoi.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Ce qui s'est passé sur une période.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ReportInput {
    /// Les dernières heures à couvrir (12 par défaut, 168 au plus).
    #[serde(default)]
    pub hours: Option<u64>,
}

/// Le plafond d'une intention.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IntentBudgetInput {
    /// L'intention (« I-3 »).
    pub intent: String,
    /// Plafond en % de la semaine Claude, de 1 à 100 ; 0 : sans plafond.
    pub cap: u8,
}

/// Une tâche proposée dans un plan.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlannedTask {
    /// Clé locale au plan (« io-queue »), utilisée par `depends_on`.
    pub key: String,
    pub title: String,
    /// Ce que l'agent doit faire, ses limites et comment vérifier.
    pub brief: String,
    pub role: Role,
    /// Voie de facturation ; abonnement par défaut.
    #[serde(default)]
    pub lane: Option<Lane>,
    /// Budget dans l'unité de la voie, en unités entières (pas en milliers) :
    /// des jetons pour l'abonnement (400 k jetons s'écrit 400000), des cents
    /// de dollar pour l'API (4 $ s'écrit 400).
    pub budget: u64,
    /// Clés d'autres tâches du plan, ou identifiants de tâches existantes (« T-12 »).
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Ce que la tâche modifiera : dossiers ou fichiers du dépôt, au plus juste
    /// (« crates/kage_i18n », « Cargo.lock » si elle ajoute une dépendance).
    /// Atlas Editor ne fait pas travailler en même temps deux tâches qui se recouvrent.
    #[serde(default)]
    pub touches: Vec<String>,
    /// Le modèle Claude de la session : haiku, sonnet, opus ou fable (voir ta consigne).
    #[serde(default)]
    pub model: Option<crate::models::ModelTier>,
    /// L'effort de réflexion de la session : low, medium, high, xhigh ou max.
    #[serde(default)]
    pub effort: Option<crate::models::Effort>,
    /// Pourquoi ce modèle et cet effort, en quelques mots (« bug de concurrence, cause inconnue »).
    #[serde(default)]
    pub choice_why: Option<String>,
}

/// Proposer le découpage d'une intention en tâches (réservé au manager).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanCommit {
    /// L'intention découpée (« I-3 »).
    pub intent: String,
    pub tasks: Vec<PlannedTask>,
    /// Tâches déjà lancées mais qu'aucune session n'a prises, que ce plan
    /// remplace (« T-4 ») ; les tâches seulement proposées sont remplacées d'office.
    #[serde(default)]
    pub replaces: Vec<String>,
}

/// Lancer les tâches proposées d'une intention (réservé à l'humain).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanLaunch {
    /// L'intention (« I-3 »).
    pub intent: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GateUpdate {
    pub gate: GateKind,
    pub state: GateState,
}

/// Rendre compte de l'avancement d'une tâche.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskUpdate {
    /// La tâche (« T-12 »).
    pub task: String,
    #[serde(default)]
    pub stage: Option<Stage>,
    /// Signaler une exception (la plus grave seulement).
    #[serde(default)]
    pub flag: Option<Flag>,
    /// Lever l'exception en cours.
    #[serde(default)]
    pub clear_flag: bool,
    #[serde(default)]
    pub gates: Vec<GateUpdate>,
    /// Consommation à ajouter, dans l'unité de la voie de la tâche.
    #[serde(default)]
    pub spent_add: Option<u64>,
    /// Budget à ajouter (réservé à l'humain et à Atlas Editor).
    #[serde(default)]
    pub budget_add: Option<u64>,
    /// Session qui porte la tâche.
    #[serde(default)]
    pub agent: Option<String>,
    /// Détacher la session de la tâche, pour qu'une autre la reprenne (réservé à Atlas Editor).
    #[serde(default)]
    pub release_agent: bool,
    /// Ce que fait l'agent en ce moment, en une ligne.
    #[serde(default)]
    pub activity: Option<String>,
    /// Le compte rendu complet de la session (réservé à Atlas Editor, qui le relève).
    #[serde(default)]
    #[schemars(skip)]
    pub report: Option<String>,
    /// Clore la tâche sans rien fusionner, avec la raison (« déjà fait par
    /// T-7 ») : elle ne retient plus la livraison de son intention. Pour le
    /// manager et l'humain ; pas une tâche en cours ni déjà fusionnée.
    #[serde(default)]
    pub close: Option<String>,
    /// Changer le modèle de sa session (manager et humain) ; vaut au prochain lancement.
    #[serde(default)]
    pub model: Option<crate::models::ModelTier>,
    /// Changer l'effort de sa session (manager et humain) ; vaut au prochain lancement.
    #[serde(default)]
    pub effort: Option<crate::models::Effort>,
    /// Pourquoi ce nouveau choix, en quelques mots.
    #[serde(default)]
    pub choice_why: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TasksList {
    #[serde(default)]
    pub stage: Option<Stage>,
    /// Ne garder que les tâches d'une intention (« I-3 »).
    #[serde(default)]
    pub intent: Option<String>,
}

/// Demander une décision à l'humain. À n'utiliser que quand la décision lui
/// revient vraiment : il n'est sollicité que pour ça.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskHuman {
    pub kind: DecisionKind,
    /// La décision, en une ligne.
    pub title: String,
    /// Le contexte utile, court.
    #[serde(default)]
    pub body: Option<String>,
    /// Tâche concernée (« T-12 »).
    #[serde(default)]
    pub task: Option<String>,
    /// Intention concernée (« I-3 »), quand la décision ne porte pas sur une tâche.
    #[serde(default)]
    pub intent: Option<String>,
    /// Pourquoi, quoi, quel risque.
    #[serde(default)]
    pub facts: Vec<Fact>,
    /// Commande exacte, pour une permission shell.
    #[serde(default)]
    pub command: Option<String>,
    /// Réponses possibles à une question (au moins deux).
    #[serde(default)]
    pub choices: Vec<Choice>,
    /// Actions en un clic ; des actions par défaut sont fournies selon le genre.
    #[serde(default)]
    pub actions: Vec<DecisionAction>,
}

/// Répondre à une décision.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DecisionResolve {
    /// La décision (« D-4 »).
    pub decision: String,
    /// Clé du choix ou identifiant de l'action.
    pub answer: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DecisionGet {
    pub decision: String,
}

/// Attendre la réponse à une décision.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DecisionWait {
    pub decision: String,
    /// Attente maximale, en secondes (600 au plus, 120 par défaut).
    #[serde(default)]
    pub timeout_seconds: Option<u32>,
}

/// Enregistrer ce qui doit servir aux agents suivants.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KnowledgeRecord {
    pub kind: KnowledgeKind,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Chercher dans le savoir du projet avant de redécouvrir quelque chose.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KnowledgeSearch {
    /// Ce que tu cherches, en quelques mots ou en une phrase (accents et
    /// pluriels indifférents) ; les entrées les plus pertinentes d'abord. Vide :
    /// les plus récentes.
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Seulement ce type d'entrées.
    #[serde(default)]
    pub kind: Option<KnowledgeKind>,
    /// Inclure les entrées retirées (pour l'historique).
    #[serde(default)]
    pub include_retired: bool,
}

/// Corriger une entrée du savoir devenue fausse ou incomplète.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KnowledgeUpdate {
    /// L'entrée (« K-12 »).
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Le texte complet, corrigé.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Ce qui change et pourquoi, en une phrase.
    pub note: String,
}

/// Retirer une entrée du savoir devenue fausse ou inutile.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KnowledgeRetire {
    /// L'entrée (« K-12 »).
    pub id: String,
    /// Pourquoi elle ne vaut plus.
    pub reason: String,
    /// L'entrée qui la remplace, s'il y en a une (« K-30 »).
    #[serde(default)]
    pub replaced_by: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ProjectStatus {}

/// Rendre la relecture croisée d’une tâche (relecteur seulement, une fois par relecture demandée).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewSubmit {
    /// Tâche relue (« T-12 »).
    pub task: String,
    /// approve : rien de bloquant, l’humain peut relire ; changes : à corriger avant lui.
    pub verdict: Verdict,
    /// Une à trois phrases : ce que tu as vérifié et ce que tu en conclus.
    pub summary: String,
    /// Points précis, les plus graves d’abord ; au moins un pour « changes ».
    #[serde(default)]
    pub findings: Vec<Finding>,
}

/// Lire la carte du projet.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ProjectMapRead {}

/// Lire la feuille de route.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RoadmapRead {
    /// Ajouter les étapes atteintes et écartées.
    #[serde(default)]
    pub include_closed: bool,
}

/// Ajouter un jalon à la feuille de route : ce qu'une intention livrera en
/// entier, jamais une simple tâche ni un reste de tâche.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RoadmapAdd {
    /// Le jalon, en quelques mots (80 caractères au plus) : « Système d’événements ».
    pub title: String,
    /// L'objectif : ce que le jalon apporte, en une ou deux phrases.
    #[serde(default)]
    pub goal: String,
    /// Le périmètre : ce qui est dedans, ce qui reste dehors.
    #[serde(default)]
    pub scope: String,
    /// Les critères de sortie, vérifiables (2 à 8 en général, 10 au plus) : tous
    /// atteints, le jalon l'est. « Les tests de désabonnement pendant la diffusion passent ».
    #[serde(default)]
    pub criteria: Vec<String>,
    /// Les jalons qui doivent être atteints avant de le lancer (« R-2 »).
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// now (Maintenant), next (Ensuite) ou later (Plus tard).
    pub horizon: Horizon,
    /// Facultatif : se placer juste après cette étape du même horizon (« R-2 ») ; sinon à la fin.
    #[serde(default)]
    pub after: Option<String>,
}

/// Faire évoluer une étape de la feuille de route ; les champs absents ne changent pas.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RoadmapUpdate {
    /// L'étape (« R-3 »).
    pub milestone: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// Les critères de sortie, réécrits en entier ; un critère inchangé garde son état.
    #[serde(default)]
    pub criteria: Option<Vec<String>>,
    /// Les jalons dont il dépend, réécrits en entier (« R-2 »).
    #[serde(default)]
    pub depends_on: Option<Vec<String>>,
    /// Au bilan : chaque critère constaté, atteint ou non, avec ce qui le montre.
    #[serde(default)]
    pub checks: Vec<CriterionCheck>,
    /// Vers un autre horizon (now, next, later), ou pour la replacer avec after.
    #[serde(default)]
    pub horizon: Option<Horizon>,
    /// Se placer juste après cette étape (« R-2 ») ; « » la met en tête de son horizon.
    #[serde(default)]
    pub after: Option<String>,
    /// active (gardée ou rouverte), reached (atteinte), dropped (écartée).
    #[serde(default)]
    pub status: Option<MilestoneStatus>,
    /// Pourquoi elle est atteinte ou écartée, en une phrase.
    #[serde(default)]
    pub reason: Option<String>,
    /// Ce qu'une intention vient de faire avancer, en une phrase.
    #[serde(default)]
    pub progress: Option<String>,
    /// L'intention dont parlent progress et checks (« I-4 »).
    #[serde(default)]
    pub intent: Option<String>,
    /// Ce qui change dans le titre ou le texte, en quelques mots.
    #[serde(default)]
    pub note: Option<String>,
}

/// Réécrire la carte du projet, en entier.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectMapUpdate {
    /// La carte complète, courte (6 000 caractères au plus) : modules et où vit
    /// quoi, fichiers clés, commandes de build et de test, conventions qui comptent.
    pub text: String,
    /// Ce qui change par rapport à la version précédente, en une phrase.
    pub note: String,
}

/// Consommation des agents et limites des abonnements.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Costs {
    /// Détailler aussi les tâches qui ont consommé (les plus coûteuses d’abord).
    #[serde(default)]
    pub by_task: bool,
}

/// Demande de permission d'une session Claude Code : l'outil qu'elle veut
/// utiliser et son entrée. La réponse humaine revient au format de Claude Code.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PermissionRequest {
    pub tool_name: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub tool_use_id: Option<String>,
}

/// Retire un `cd "<dossier>" && ` (ou `;`) en tête : le titre dit ce qui est
/// lancé, la commande complète reste affichée telle quelle.
fn strip_cd(line: &str) -> &str {
    let trimmed = line.trim_start();
    if !(trimmed.starts_with("cd ") || trimmed.starts_with("Set-Location ")) {
        return line;
    }
    for sep in ["&&", ";"] {
        if let Some((_, rest)) = trimmed.split_once(sep) {
            return rest.trim_start();
        }
    }
    line
}

impl PermissionRequest {
    pub fn kind(&self) -> DecisionKind {
        match self.tool_name.as_str() {
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => DecisionKind::PermEdit,
            "WebFetch" | "WebSearch" => DecisionKind::PermWeb,
            _ => DecisionKind::PermShell,
        }
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.input.get(name).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
    }

    /// L'entrée de `zyvro_ask_human` qui pose la question à l'humain.
    pub fn ask(&self, task: Option<TaskId>) -> Value {
        let tool = self.tool_name.as_str();
        let (title, command, what) = match tool {
            "Bash" | "PowerShell" => {
                let cmd = self.field("command").unwrap_or("");
                let first = strip_cd(cmd.lines().next().unwrap_or("")).chars().take(80).collect::<String>();
                (format!("Lancer « {first} »"), Some(cmd.to_owned()), self.field("description").map(str::to_owned))
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                let path = self.field("file_path").or_else(|| self.field("notebook_path")).unwrap_or("un fichier");
                (format!("Modifier {path}"), None, None)
            }
            "WebFetch" => (format!("Lire {}", self.field("url").unwrap_or("une page web")), None, self.field("prompt").map(str::to_owned)),
            "WebSearch" => (format!("Chercher « {} » sur le web", self.field("query").unwrap_or("")), None, None),
            other => {
                let mut input = self.input.to_string();
                if input.len() > 400 {
                    input = input.chars().take(400).collect::<String>() + "…";
                }
                (format!("Utiliser l’outil {other}"), None, Some(input))
            }
        };
        let mut facts = vec![json!({ "label": "Outil", "text": tool })];
        if let Some(what) = what {
            facts.push(json!({ "label": "Pourquoi", "text": what }));
        }
        json!({
            "kind": self.kind(),
            "title": title,
            "task": task.map(|t| t.to_string()),
            "facts": facts,
            "command": command,
        })
    }

    /// La réponse attendue par Claude Code, selon la réponse de l'humain
    /// (actions par défaut des permissions : « once », « session », « deny »).
    pub fn reply(&self, answer: &str, note: Option<&str>) -> Value {
        match answer {
            "once" | "session" | ALWAYS => json!({ "behavior": "allow", "updatedInput": self.input }),
            _ => json!({
                "behavior": "deny",
                "message": match note {
                    Some(note) => format!("Refusé par l’humain : {note}"),
                    None => "Refusé par l’humain. Cherche une autre voie ou demande-lui avec zyvro_ask_human.".to_owned(),
                },
            }),
        }
    }
}

// ---------------------------------------------------------------- catalogue

pub struct ToolSpec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    schema: fn() -> Value,
}

impl ToolSpec {
    /// Schéma JSON de l'entrée, tel qu'un agent le lit.
    pub fn input_schema(&self) -> serde_json::Map<String, Value> {
        match (self.schema)() {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        }
    }
}

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(Value::Null)
}

pub fn catalog() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: INTENT_SUBMIT,
            title: "Donner une intention",
            description: "Enregistre une intention (un objectif en langage courant). Le manager la découpera en tâches.",
            read_only: false,
            schema: schema::<IntentSubmit>,
        },
        ToolSpec {
            name: INTENTS_LIST,
            title: "Lister les intentions",
            description: "Liste les intentions, avec leur statut et leurs tâches.",
            read_only: true,
            schema: schema::<IntentsList>,
        },
        ToolSpec {
            name: INTENT_UPDATE,
            title: "Changer le statut ou le titre d’une intention",
            description: "Clôt, abandonne ou rouvre une intention (status), ou lui donne un titre court (title : 3 à 6 mots, 60 caractères au plus, sans point final) ; l’un, l’autre ou les deux. Le titre est réservé à l’humain et au manager, et le manager ne remplace jamais un titre donné par l’humain.",
            read_only: false,
            schema: schema::<IntentUpdate>,
        },
        ToolSpec {
            name: INTENT_BUDGET,
            title: "Plafonner une intention",
            description: "Fixe le plafond de consommation d’une intention, en % de la semaine Claude (0 : sans plafond). Au plafond, Atlas Editor ne lance plus de session pour elle et demande à l’humain de le relever, de livrer ce qui est fait ou d’abandonner. Réservé à l’humain.",
            read_only: false,
            schema: schema::<IntentBudgetInput>,
        },
        ToolSpec {
            name: INTENT_MESSAGE,
            title: "Écrire dans le fil d’une intention",
            description: "Ajoute un message au fil d’une intention. Un message de l’humain est remis au manager, qui répond dans le fil et peut ajuster le plan. title, facultatif, donne à l’intention un titre court s’il n’en a pas encore (ou si c’est le manager qui l’avait nommée).",
            read_only: false,
            schema: schema::<IntentMessageInput>,
        },
        ToolSpec {
            name: POLICY_SET,
            title: "Changer les réglages du projet",
            description: "Réservé à l’humain. Fusion automatique des tâches vertes, seuil d’usage où Atlas Editor s’arrête de lancer des agents, commandes que les sessions lancent sans demander.",
            read_only: false,
            schema: schema::<PolicySet>,
        },
        ToolSpec {
            name: PLAN_COMMIT,
            title: "Proposer un plan",
            description: "Réservé au manager. Propose le découpage d’une intention en tâches avec leurs dépendances, rôles, voies et budgets. L’humain lance le plan ; jusque-là, un nouveau plan remplace les tâches proposées. Sur une intention déjà lancée, les tâches s’ajoutent et sont proposées à leur tour ; pour changer une tâche lancée qu’aucune session n’a encore prise, redonne-la et nomme-la dans replaces.",
            read_only: false,
            schema: schema::<PlanCommit>,
        },
        ToolSpec {
            name: PLAN_LAUNCH,
            title: "Lancer un plan",
            description: "Réservé à l’humain. Lance les tâches proposées d’une intention : les sessions peuvent les prendre.",
            read_only: false,
            schema: schema::<PlanLaunch>,
        },
        ToolSpec {
            name: TASK_UPDATE,
            title: "Mettre à jour une tâche",
            description: "Rend compte de l’avancement : étape, barrières (build, tests, format, revue, approbation, fusion), consommation, activité, exception. Le manager y clôt aussi une tâche devenue sans objet (close).",
            read_only: false,
            schema: schema::<TaskUpdate>,
        },
        ToolSpec {
            name: TASKS_LIST,
            title: "Lister les tâches",
            description: "Liste les tâches (forme compacte), filtrées par étape ou par intention.",
            read_only: true,
            schema: schema::<TasksList>,
        },
        ToolSpec {
            name: ASK_HUMAN,
            title: "Demander une décision à l’humain",
            description: "Crée une décision pour l’humain, dans le fil de son intention (celle de la tâche, ou intent) ou, sans intention, dans l’Atelier. À n’utiliser que si la décision revient vraiment à l’humain. Donne pourquoi, quoi et le risque ; pour une question, propose au moins deux réponses et marque celle que tu recommandes. Renvoie tout de suite l’identifiant : une session appelle ensuite zyvro_decision_wait ; le manager termine son tour (la réponse arrive dans le fil).",
            read_only: false,
            schema: schema::<AskHuman>,
        },
        ToolSpec {
            name: DECISION_RESOLVE,
            title: "Répondre à une décision",
            description: "Répond à une décision ouverte. Le manager ne peut trancher seul que les permissions ; les questions reviennent à l’humain. Une réponse humaine à une question est ajoutée au savoir du projet.",
            read_only: false,
            schema: schema::<DecisionResolve>,
        },
        ToolSpec {
            name: DECISION_GET,
            title: "Lire une décision",
            description: "Renvoie une décision et sa réponse, si elle en a une.",
            read_only: true,
            schema: schema::<DecisionGet>,
        },
        ToolSpec {
            name: DECISION_WAIT,
            title: "Attendre une décision",
            description: "Attend la réponse à une décision, jusqu’au délai donné. Si le délai expire, rappelle l’outil plus tard ; la décision reste ouverte.",
            read_only: true,
            schema: schema::<DecisionWait>,
        },
        ToolSpec {
            name: KNOWLEDGE_RECORD,
            title: "Enregistrer du savoir",
            description: "Ajoute au savoir du projet une convention, un fait établi ou une leçon, pour les agents qui viendront après. Court et vérifiable. Refusé si une entrée dit déjà la même chose : corrige-la plutôt (zyvro_knowledge_update). La structure du dépôt et les commandes vont dans la carte du projet, pas ici.",
            read_only: false,
            schema: schema::<KnowledgeRecord>,
        },
        ToolSpec {
            name: KNOWLEDGE_SEARCH,
            title: "Chercher dans le savoir",
            description: "Cherche dans le savoir du projet (décisions de l’humain, conventions, faits, leçons), les entrées les plus pertinentes d’abord : n’importe quel mot de la requête compte. À consulter avant de redécouvrir quelque chose.",
            read_only: true,
            schema: schema::<KnowledgeSearch>,
        },
        ToolSpec {
            name: KNOWLEDGE_UPDATE,
            title: "Corriger du savoir",
            description: "Corrige une entrée du savoir devenue fausse ou incomplète, plutôt que d’en ajouter une autre. Les décisions de l’humain ne sont modifiables que par lui.",
            read_only: false,
            schema: schema::<KnowledgeUpdate>,
        },
        ToolSpec {
            name: KNOWLEDGE_RETIRE,
            title: "Retirer du savoir",
            description: "Retire une entrée du savoir devenue fausse ou inutile, avec la raison (et l’entrée qui la remplace, s’il y en a une). Elle ne sera plus proposée aux agents. Les décisions de l’humain ne sont retirées que par lui.",
            read_only: false,
            schema: schema::<KnowledgeRetire>,
        },
        ToolSpec {
            name: PERMISSION_REQUEST,
            title: "Demander une permission",
            description: "Outil de permission des sessions lancées par Atlas Editor : la demande devient une décision pour l’humain, et la réponse revient au format attendu (allow ou deny). Les sessions l’appellent automatiquement ; inutile de l’appeler à la main.",
            read_only: false,
            schema: schema::<PermissionRequest>,
        },
        ToolSpec {
            name: PROJECT_MAP,
            title: "Carte du projet",
            description: "La carte du projet : où vivent les choses, comment on construit et teste, les conventions qui comptent. Atlas Editor la donne déjà au manager et aux sessions à leur lancement ; cet outil la relit.",
            read_only: true,
            schema: schema::<ProjectMapRead>,
        },
        ToolSpec {
            name: PROJECT_MAP_UPDATE,
            title: "Mettre à jour la carte du projet",
            description: "Réécrit la carte du projet en entier quand elle manque, est fausse ou incomplète (nouveau module, fichier clé déplacé, nouvelle commande, convention). Courte : elle est lue à chaque lancement d’agent. Garde ce qui reste vrai, corrige le reste.",
            read_only: false,
            schema: schema::<ProjectMapUpdate>,
        },
        ToolSpec {
            name: ROADMAP,
            title: "Feuille de route",
            description: "La feuille de route du projet : ses jalons par horizon (Maintenant, Ensuite, Plus tard), avec objectif, périmètre, critères de sortie (atteints ou non), dépendances et intentions. Atlas Editor en donne déjà l’essentiel au manager.",
            read_only: true,
            schema: schema::<RoadmapRead>,
        },
        ToolSpec {
            name: ROADMAP_ADD,
            title: "Ajouter un jalon à la feuille de route",
            description: "Ajoute un jalon : ce qu’une intention livrera en entier, de quoi utiliser ou montrer un résultat complet. Objectif, périmètre, critères de sortie vérifiables (au moins un, 2 à 8 en général) et jalons dont il dépend. Jamais une simple tâche, un reste de tâche ou une vérification isolée : ceux-là vont dans le jalon qu’ils complètent. Venant du manager, il est proposé à l’humain, qui le garde ou l’écarte. Refusé si un jalon ouvert dit déjà la même chose.",
            read_only: false,
            schema: schema::<RoadmapAdd>,
        },
        ToolSpec {
            name: ROADMAP_UPDATE,
            title: "Faire évoluer un jalon",
            description: "Au bilan d’une intention, constate chaque critère de sortie (checks : numéro, atteint ou non, ce qui le montre ; intent). L’humain réécrit un jalon, le déplace (horizon, after), le garde (active), l’écarte (dropped), le rouvre ou le dit atteint ; un jalon est atteint quand l’humain valide une livraison qui remplit tous ses critères. Le manager ne réécrit ni ne déplace que ses propres propositions encore en attente.",
            read_only: false,
            schema: schema::<RoadmapUpdate>,
        },
        ToolSpec {
            name: CHECKS_SET,
            title: "Définir les vérifications",
            description: "Définit les commandes de vérification du projet (build, tests, format) qu’Atlas Editor lance lui-même sur la branche de chaque tâche avant sa relecture. Réservé à l’humain : ces commandes exécutent le code écrit par les sessions. Toutes absentes : pas de vérifications.",
            read_only: false,
            schema: schema::<Checks>,
        },
        ToolSpec {
            name: REVIEW_SUBMIT,
            title: "Rendre une relecture",
            description: "Rend la relecture croisée d’une tâche qu’Atlas Editor t’a confiée : verdict (approve ou changes), résumé, points précis. « changes » renvoie la tâche à sa session avec tes points ; « approve » la passe à l’humain. Réservé au relecteur, jamais à l’auteur de la tâche.",
            read_only: false,
            schema: schema::<ReviewSubmit>,
        },
        ToolSpec {
            name: COSTS,
            title: "Coûts et limites",
            description: "Jetons consommés par les agents (aujourd’hui, 7 et 30 jours), coût équivalent au prix de l’API, et limites des abonnements telles que les CLI les rapportent (utilisation, réinitialisation). À lire avant de fixer des budgets : quand une limite est haute, découpe plus court.",
            read_only: true,
            schema: schema::<Costs>,
        },
        ToolSpec {
            name: AUTOPILOT,
            title: "Pilote automatique",
            description: "Lance (start, budget en % de la semaine Claude, until facultatif) ou arrête (stop) le pilote automatique : Atlas Editor ouvre les jalons de « Maintenant » l’un après l’autre, lance leur plan quand il tient sous le plafond, et s’arrête au budget, à l’heure dite ou quand plus rien n’est prêt. Les livraisons attendent l’humain. Réservé à l’humain (Atlas Editor l’arrête aussi).",
            read_only: false,
            schema: schema::<AutopilotInput>,
        },
        ToolSpec {
            name: REPORT,
            title: "Ce qui s’est passé",
            description: "Le rapport des dernières heures (12 par défaut) : intentions livrées, jalons atteints, tâches fusionnées, pushes et CI, arrêts (échecs, plafonds, chien de garde), décisions en attente, ce qu’Atlas Editor a fait seul et ce que ça a coûté en part des limites.",
            read_only: true,
            schema: schema::<ReportInput>,
        },
        ToolSpec {
            name: PROJECT_STATUS,
            title: "État du projet",
            description: "Résumé chiffré : intentions ouvertes, tâches par étape, décisions en attente, entrées de savoir.",
            read_only: true,
            schema: schema::<ProjectStatus>,
        },
    ]
}

// ---------------------------------------------------------------- exécution

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    UnknownTool(String),
    BadArguments(String),
    NotFound(String),
    Invalid(String),
    Forbidden(String),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolError::UnknownTool(name) => write!(f, "outil inconnu : {name}"),
            ToolError::BadArguments(msg) => write!(f, "arguments invalides : {msg}"),
            ToolError::NotFound(msg) => write!(f, "introuvable : {msg}"),
            ToolError::Invalid(msg) => write!(f, "refusé : {msg}"),
            ToolError::Forbidden(msg) => write!(f, "non autorisé : {msg}"),
        }
    }
}

impl std::error::Error for ToolError {}

/// Ce qu'un appel d'outil produit.
#[derive(Debug)]
pub struct Outcome {
    pub events: Vec<EventKind>,
    pub output: Value,
}

impl Outcome {
    fn read(output: Value) -> Self {
        Self { events: Vec::new(), output }
    }
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T, ToolError> {
    let value = if value.is_null() { Value::Object(Default::default()) } else { value };
    serde_json::from_value(value).map_err(|e| ToolError::BadArguments(e.to_string()))
}

fn parse_id<T: std::str::FromStr<Err = String>>(s: &str) -> Result<T, ToolError> {
    s.parse().map_err(ToolError::BadArguments)
}

fn require(cond: bool, msg: impl Into<String>) -> Result<(), ToolError> {
    if cond { Ok(()) } else { Err(ToolError::Invalid(msg.into())) }
}

/// Exécute un outil pour `actor`, au temps `now` (millisecondes Unix).
pub fn execute(state: &ProjectState, actor: &Actor, tool: &str, input: Value, now: u64) -> Result<Outcome, ToolError> {
    match tool {
        INTENT_SUBMIT => intent_submit(state, actor, args(input)?, now),
        INTENTS_LIST => Ok(intents_list(state, args(input)?)),
        INTENT_UPDATE => intent_update(state, actor, args(input)?),
        INTENT_MESSAGE => intent_message(state, actor, args(input)?, now),
        POLICY_SET => policy_set(state, actor, args(input)?),
        INTENT_BUDGET => intent_budget(state, actor, args(input)?),
        PLAN_COMMIT => plan_commit(state, actor, args(input)?, now),
        PLAN_LAUNCH => plan_launch(state, actor, args(input)?),
        TASK_UPDATE => task_update(state, actor, args(input)?),
        TASKS_LIST => tasks_list(state, args(input)?),
        ASK_HUMAN => ask_human(state, actor, args(input)?, now),
        DECISION_RESOLVE => decision_resolve(state, actor, args(input)?, now),
        DECISION_GET | DECISION_WAIT => {
            let id = match tool {
                DECISION_GET => args::<DecisionGet>(input)?.decision,
                _ => args::<DecisionWait>(input)?.decision,
            };
            let id: DecisionId = parse_id(&id)?;
            let decision = state.decisions.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
            Ok(Outcome::read(decision_view(decision)))
        }
        KNOWLEDGE_RECORD => knowledge_record(state, actor, args(input)?, now),
        KNOWLEDGE_SEARCH => Ok(knowledge_search(state, args(input)?)),
        KNOWLEDGE_UPDATE => knowledge_update(state, actor, args(input)?),
        KNOWLEDGE_RETIRE => knowledge_retire(state, actor, args(input)?, now),
        PROJECT_STATUS => Ok(project_status(state)),
        COSTS => Ok(costs(state, args(input)?, now)),
        REPORT => Ok(report_read(state, args(input)?, now)),
        AUTOPILOT => autopilot(state, actor, args(input)?, now),
        REVIEW_SUBMIT => review_submit(state, actor, args(input)?, now),
        CHECKS_SET => checks_set(actor, args(input)?),
        PROJECT_MAP => Ok(project_map_read(state)),
        PROJECT_MAP_UPDATE => project_map_update(state, actor, args(input)?, now),
        ROADMAP => Ok(roadmap_read(state, args(input)?)),
        ROADMAP_ADD => roadmap_add(state, actor, args(input)?, now),
        ROADMAP_UPDATE => roadmap_update(state, actor, args(input)?),
        PERMISSION_REQUEST => Err(ToolError::Invalid("cet outil attend l’humain : il est exécuté par le moteur".into())),
        other => Err(ToolError::UnknownTool(other.to_owned())),
    }
}

fn intent_submit(state: &ProjectState, actor: &Actor, input: IntentSubmit, now: u64) -> Result<Outcome, ToolError> {
    // Atlas Editor n'ouvre une intention que pour la feuille de route : lancer une
    // de ses étapes, ou en demander au manager (« Proposer la suite »).
    let for_roadmap = input.milestone.is_some() || crate::roadmap::is_proposal_request(&input.text);
    let allowed = matches!(actor, Actor::Human | Actor::Manager) || (*actor == Actor::System && for_roadmap);
    if !allowed {
        return Err(ToolError::Forbidden("seuls l’humain et le manager donnent des intentions".into()));
    }
    let text = input.text.trim().to_owned();
    require(!text.is_empty(), "l’intention est vide")?;
    let milestone = input.milestone.as_deref().map(|m| linkable(state, m)).transpose()?;
    // Un jalon ne se lance qu'une fois atteints ceux dont il dépend.
    if let Some(m) = milestone.and_then(|id| state.milestone(id)) {
        let waiting = crate::autopilot::waiting_deps(state, m);
        if !waiting.is_empty() {
            let list: Vec<String> = waiting.iter().map(ToString::to_string).collect();
            return Err(ToolError::Invalid(format!("{} dépend de {}, pas encore atteint", m.id, list.join(", "))));
        }
    }
    let id = state.next_intent_id();
    let first = Message { from: actor.clone(), text: text.clone(), at: now };
    let intent = Intent {
        id,
        text,
        author: actor.clone(),
        status: IntentStatus::Open,
        created_at: now,
        tasks: Vec::new(),
        messages: vec![first],
        manager_read: 0,
        finished_at: None,
        name: None,
        named_by: None,
        milestone,
        budget: (state.policy.intent_cap > 0).then_some(IntentBudget { cap: state.policy.intent_cap, reached_at: None }),
    };
    Ok(Outcome {
        events: vec![EventKind::IntentSubmitted { intent }],
        output: json!({ "intent": id, "status": "open" }),
    })
}

fn intents_list(state: &ProjectState, input: IntentsList) -> Outcome {
    let rows: Vec<Value> = state
        .intents
        .values()
        .filter(|i| input.status.is_none_or(|s| s == i.status))
        .map(|i| json!({ "id": i.id, "title": i.title(), "text": i.text, "status": i.status, "tasks": i.tasks, "messages": i.messages.len(), "milestone": i.milestone }))
        .collect();
    Outcome::read(json!({ "intents": rows }))
}

fn intent_update(state: &ProjectState, actor: &Actor, input: IntentUpdate) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::Manager | Actor::System) {
        return Err(ToolError::Forbidden("seuls l’humain, le manager et Atlas Editor changent une intention".into()));
    }
    let id: IntentId = parse_id(&input.intent)?;
    let intent = state.intents.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(
        input.status.is_some() || input.title.is_some() || input.milestone.is_some(),
        "donne un statut (status), un titre (title) ou une étape (milestone)",
    )?;
    let mut events = Vec::new();
    if let Some(raw) = &input.milestone {
        if !matches!(actor, Actor::Human | Actor::Manager) {
            return Err(ToolError::Forbidden("seuls l’humain et le manager rattachent une intention".into()));
        }
        let milestone = if raw.trim().is_empty() { None } else { Some(linkable(state, raw)?) };
        if milestone != intent.milestone {
            events.push(EventKind::IntentLinked { intent: id, milestone });
        }
    }
    let mut title = intent.title();
    if let Some(raw) = &input.title {
        if !matches!(actor, Actor::Human | Actor::Manager) {
            return Err(ToolError::Forbidden("seuls l’humain et le manager nomment une intention".into()));
        }
        if !intent.may_rename(actor) {
            return Err(ToolError::Forbidden(format!("l’humain a nommé {id} « {title} » : ce titre reste")));
        }
        let name = clean_name(raw).ok_or_else(|| ToolError::Invalid("le titre est vide".into()))?;
        if intent.name.as_deref() != Some(name.as_str()) || intent.named_by.as_ref() != Some(actor) {
            title = name.clone();
            events.push(EventKind::IntentRenamed { intent: id, name });
        }
    }
    let mut status = intent.status;
    if let Some(new) = input.status.filter(|s| *s != intent.status) {
        status = new;
        events.push(EventKind::IntentStatusChanged { intent: id, status });
    }
    if events.is_empty() {
        let what = if input.title.is_some() {
            "ce titre"
        } else if input.status.is_some() {
            "ce statut"
        } else {
            "ce rattachement"
        };
        return Err(ToolError::Invalid(format!("{id} a déjà {what}")));
    }
    let milestone = events
        .iter()
        .find_map(|e| match e {
            EventKind::IntentLinked { milestone, .. } => Some(*milestone),
            _ => None,
        })
        .unwrap_or(intent.milestone);
    Ok(Outcome { events, output: json!({ "intent": id, "status": status, "title": title, "milestone": milestone }) })
}

fn intent_message(state: &ProjectState, actor: &Actor, input: IntentMessageInput, now: u64) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::Manager | Actor::System) {
        return Err(ToolError::Forbidden("le fil d’une intention est celui de l’humain et du manager".into()));
    }
    let id: IntentId = parse_id(&input.intent)?;
    let intent = state.intents.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(intent.status != IntentStatus::Dropped, format!("{id} est abandonnée"))?;
    let text = input.text.trim().to_owned();
    require(!text.is_empty(), "le message est vide")?;
    let message = Message { from: actor.clone(), text, at: now };
    let mut events = vec![EventKind::IntentMessage { intent: id, message }];
    // Le titre accompagne la réponse : il ne la fait jamais refuser. Un nom
    // donné par l'humain n'est pas remplacé par celui du manager.
    let name = input.title.as_deref().and_then(clean_name).filter(|n| intent.may_rename(actor) && (intent.name.as_deref() != Some(n) || intent.named_by.as_ref() != Some(actor)));
    let title = name.clone().unwrap_or_else(|| intent.title());
    if let Some(name) = name {
        events.push(EventKind::IntentRenamed { intent: id, name });
    }
    Ok(Outcome { events, output: json!({ "intent": id, "messages": intent.messages.len() + 1, "title": title }) })
}

fn intent_budget(state: &ProjectState, actor: &Actor, input: IntentBudgetInput) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::System) {
        return Err(ToolError::Forbidden("le plafond d’une intention revient à l’humain".into()));
    }
    let id: IntentId = parse_id(&input.intent)?;
    let intent = state.intents.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(!intent.status.is_closed(), format!("{id} est close"))?;
    let cap = input.cap.min(crate::budget::MAX_CAP);
    let current = intent.budget.unwrap_or_default();
    require(current.cap != cap || current.reached_at.is_some(), format!("{id} a déjà ce plafond"))?;
    Ok(Outcome { events: vec![EventKind::IntentBudgetSet { intent: id, cap }], output: json!({ "intent": id, "cap": cap }) })
}

fn policy_set(state: &ProjectState, actor: &Actor, input: PolicySet) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::System) {
        return Err(ToolError::Forbidden("les réglages du projet reviennent à l’humain".into()));
    }
    let mut policy = state.policy.clone();
    if let Some(auto) = input.auto_merge {
        policy.auto_merge = auto;
    }
    if let Some(pause) = input.pause_at {
        policy.pause_at = pause;
    }
    if let Some(commands) = input.allowed_commands {
        policy.allowed_commands = commands;
    }
    if let Some(n) = input.max_sessions {
        policy.max_sessions = n;
    }
    if let Some(free) = input.autonomous {
        policy.autonomous = free;
    }
    if let Some(chain) = input.chain_plans {
        policy.chain_plans = chain;
    }
    if let Some(chain) = input.chain_roadmap {
        policy.chain_roadmap = chain;
    }
    if let Some(publish) = input.publish {
        policy.publish = publish;
    }
    if let Some(manager) = input.manager {
        policy.manager = manager;
    }
    if let Some(reviewer) = input.reviewer {
        policy.reviewer = reviewer;
    }
    if let Some(model) = input.max_model {
        policy.max_model = model;
    }
    if let Some(effort) = input.max_effort {
        policy.max_effort = effort;
    }
    if let Some(cap) = input.intent_cap {
        policy.intent_cap = cap;
    }
    if let Some(paused) = input.paused {
        policy.paused = paused;
    }
    let policy = policy.normalized();
    require(policy != state.policy, "ces réglages sont déjà en place")?;
    let output = serde_json::to_value(&policy).unwrap_or(Value::Null);
    Ok(Outcome { events: vec![EventKind::PolicyChanged { policy }], output })
}

fn plan_commit(state: &ProjectState, actor: &Actor, input: PlanCommit, now: u64) -> Result<Outcome, ToolError> {
    if *actor != Actor::Manager {
        return Err(ToolError::Forbidden("seul le manager engage un plan".into()));
    }
    let intent_id: IntentId = parse_id(&input.intent)?;
    let intent = state.intents.get(&intent_id).ok_or_else(|| ToolError::NotFound(intent_id.to_string()))?;
    require(intent.status != IntentStatus::Dropped, format!("{intent_id} est abandonnée"))?;
    // Le nouveau plan remplace les tâches encore proposées de cette intention,
    // et celles, lancées mais pas commencées, qu'il nomme.
    let mut replaces: Vec<TaskId> = state.proposed_tasks(intent_id).iter().map(|t| t.id).collect();
    for named in &input.replaces {
        let id: TaskId = parse_id(named)?;
        let task = state.tasks.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
        require(task.intent == intent_id, format!("{id} n’est pas une tâche de {intent_id}"))?;
        require(task.untouched(), format!("{id} est déjà commencée : elle ne peut plus être remplacée"))?;
        if !replaces.contains(&id) {
            replaces.push(id);
        }
    }
    require(!input.tasks.is_empty(), "le plan ne contient aucune tâche")?;
    require(input.tasks.len() <= MAX_PLAN_TASKS, format!("au plus {MAX_PLAN_TASKS} tâches par plan"))?;

    // Clés uniques, identifiants attribués dans l'ordre du plan.
    let mut ids: HashMap<&str, TaskId> = HashMap::new();
    for (i, t) in input.tasks.iter().enumerate() {
        let key = t.key.trim();
        require(!key.is_empty(), format!("la tâche n° {} n’a pas de clé", i + 1))?;
        require(!t.title.trim().is_empty(), format!("la tâche « {key} » n’a pas de titre"))?;
        match t.lane.unwrap_or_default() {
            Lane::Subscription => require(
                t.budget >= MIN_TOKEN_BUDGET,
                format!(
                    "le budget de « {key} » est en jetons entiers : {} jetons, c’est trop peu (400 k s’écrit 400000)",
                    t.budget
                ),
            )?,
            Lane::Api => require(t.budget >= 10, format!("le budget de « {key} » est en cents : au moins 10"))?,
        }
        let previous = ids.insert(key, state.next_task_id(i as u32));
        require(previous.is_none(), format!("la clé « {key} » apparaît deux fois"))?;
    }

    // Dépendances : une clé du plan ou une tâche existante.
    let mut deps: Vec<Vec<TaskId>> = Vec::with_capacity(input.tasks.len());
    for t in &input.tasks {
        let mut list = Vec::new();
        for dep in &t.depends_on {
            let dep = dep.trim();
            let id = match ids.get(dep) {
                Some(id) => *id,
                None => {
                    let id: TaskId = dep.parse().map_err(|_| {
                        ToolError::Invalid(format!("« {} » dépend de « {dep} », inconnue dans ce plan", t.key))
                    })?;
                    require(state.task_known(id), format!("{id} n’existe pas"))?;
                    require(!replaces.contains(&id), format!("{id} est remplacée par ce plan : redonne-la dans le plan et utilise sa clé"))?;
                    id
                }
            };
            require(id != ids[t.key.trim()], format!("« {} » dépend d’elle-même", t.key))?;
            list.push(id);
        }
        deps.push(list);
    }
    require(!has_cycle(&input.tasks, &ids, &deps), "les dépendances du plan forment un cycle")?;

    let tasks: Vec<Task> = input
        .tasks
        .iter()
        .zip(deps)
        .map(|(t, depends_on)| Task {
            id: ids[t.key.trim()],
            intent: intent_id,
            title: t.title.trim().to_owned(),
            brief: t.brief.trim().to_owned(),
            role: t.role,
            lane: t.lane.unwrap_or_default(),
            budget: t.budget,
            spent: 0,
            depends_on,
            stage: Stage::Draft,
            flag: None,
            gates: Default::default(),
            agent: None,
            activity: None,
            summary: None,
            report: None,
            closed: None,
            model: t.model,
            effort: t.effort,
            choice_why: t.choice_why.as_deref().map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned),
            touches: {
                let mut touches: Vec<String> = t.touches.iter().map(|p| crate::work::normalize_path(p)).filter(|p| !p.is_empty()).collect();
                touches.sort();
                touches.dedup();
                touches
            },
            created_at: now,
            updated_at: now,
        })
        .collect();

    let created: Vec<Value> = tasks.iter().map(|t| json!({ "key": key_of(&ids, t.id), "id": t.id })).collect();
    Ok(Outcome {
        events: vec![EventKind::PlanCommitted { intent: intent_id, tasks, proposed: true, replaces: replaces.clone() }],
        output: json!({
            "intent": intent_id,
            "tasks": created,
            "replaced": replaces,
            "status": "proposed",
            "next": "L’humain lance le plan ou t’écrit dans le fil. Termine par un court message qui le présente.",
        }),
    })
}

fn plan_launch(state: &ProjectState, actor: &Actor, input: PlanLaunch) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::System) {
        return Err(ToolError::Forbidden("seul l’humain lance un plan".into()));
    }
    let id: IntentId = parse_id(&input.intent)?;
    let intent = state.intents.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(intent.status != IntentStatus::Dropped, format!("{id} est abandonnée"))?;
    let proposed: Vec<TaskId> = state.proposed_tasks(id).iter().map(|t| t.id).collect();
    require(!proposed.is_empty(), format!("{id} n’a pas de tâche proposée à lancer"))?;
    let mut events = Vec::new();
    if intent.status != IntentStatus::Planned {
        events.push(EventKind::IntentStatusChanged { intent: id, status: IntentStatus::Planned });
    }
    for task in &proposed {
        let patch = TaskPatch { stage: Some(Stage::Ready), ..Default::default() };
        events.push(EventKind::TaskUpdated { task: *task, patch });
    }
    Ok(Outcome { events, output: json!({ "intent": id, "launched": proposed }) })
}

fn key_of<'a>(ids: &HashMap<&'a str, TaskId>, id: TaskId) -> &'a str {
    ids.iter().find(|(_, v)| **v == id).map(|(k, _)| *k).unwrap_or("")
}

/// Détecte un cycle parmi les dépendances internes au plan (parcours en profondeur).
fn has_cycle(tasks: &[PlannedTask], ids: &HashMap<&str, TaskId>, deps: &[Vec<TaskId>]) -> bool {
    let index: HashMap<TaskId, usize> = tasks.iter().enumerate().map(|(i, t)| (ids[t.key.trim()], i)).collect();
    // 0 : pas vu, 1 : en cours, 2 : fini.
    let mut mark = vec![0u8; tasks.len()];
    fn visit(i: usize, deps: &[Vec<TaskId>], index: &HashMap<TaskId, usize>, mark: &mut [u8]) -> bool {
        match mark[i] {
            1 => return true,
            2 => return false,
            _ => {}
        }
        mark[i] = 1;
        for dep in &deps[i] {
            if let Some(&j) = index.get(dep)
                && visit(j, deps, index, mark) {
                    return true;
                }
        }
        mark[i] = 2;
        false
    }
    (0..tasks.len()).any(|i| visit(i, deps, &index, &mut mark))
}

fn task_update(state: &ProjectState, actor: &Actor, input: TaskUpdate) -> Result<Outcome, ToolError> {
    let id: TaskId = parse_id(&input.task)?;
    let task = state.tasks.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;

    if let Some(stage) = input.stage
        && stage >= Stage::Running && task.stage < Stage::Running {
            let missing: Vec<String> = task
                .depends_on
                .iter()
                .filter(|d| !state.task_done(**d))
                .map(ToString::to_string)
                .collect();
            require(missing.is_empty(), format!("{id} attend encore {}", missing.join(", ")))?;
        }

    let privileged = matches!(actor, Actor::Human | Actor::System);
    // Rendre compte, c'est aussi laisser la carte juste pour les suivants : une
    // session qui a travaillé dans une zone dont la carte ne dit rien l'y ajoute
    // avant sa review (dans le même tour, presque sans frais). Pas quand la
    // carte est presque pleine : on ne coince jamais une session.
    let session = matches!(actor, Actor::Agent(name) if !name.starts_with("relecture-"));
    if session
        && input.stage == Some(Stage::Review)
        && task.stage != Stage::Review
        && let Some(map) = state.project_map.as_ref().filter(|m| m.has_room())
    {
        let missing = map.unmapped(&task.touches);
        require(
            missing.is_empty(),
            format!(
                "avant la review : la carte du projet ne dit rien de {}, où tu as travaillé. Ajoute-y l’essentiel pour les agents suivants (à quoi ça sert, fichiers clés, comment le tester) avec zyvro_project_map_update, en gardant le reste, puis repasse en review.",
                missing.join(", ")
            ),
        )?;
    }
    if let Some(why) = &input.close {
        require(privileged || *actor == Actor::Manager, "seuls le manager, l’humain et Atlas Editor closent une tâche")?;
        require(!why.trim().is_empty(), "dis pourquoi la tâche est close")?;
        require(!task.done(), format!("{id} est déjà finie"))?;
        require(
            !matches!(task.stage, Stage::Running | Stage::Verifying | Stage::Approved),
            format!("{id} est en cours : attends qu’elle s’arrête ou passe en revue"),
        )?;
    }
    if (input.model.is_some() || input.effort.is_some()) && !(privileged || *actor == Actor::Manager) {
        return Err(ToolError::Forbidden("le modèle et l’effort d’une tâche reviennent au manager et à l’humain".into()));
    }
    if (input.budget_add.is_some() || input.release_agent || input.report.is_some()) && !privileged {
        return Err(ToolError::Forbidden("seuls l’humain et Atlas Editor changent le budget, détachent une session ou relèvent son compte rendu".into()));
    }
    // Une session ne valide pas elle-même sa revue, son approbation ou sa fusion.
    let protected = input.gates.iter().any(|g| matches!(g.gate, GateKind::Review | GateKind::Approval | GateKind::Merge));
    if protected && !privileged {
        return Err(ToolError::Forbidden(
            "les barrières revue, approbation et fusion passent par la relecture (zyvro_review_submit), l’humain et Atlas Editor".into(),
        ));
    }
    // Les barrières vérifiées par Atlas Editor ne se déclarent pas.
    let checks = state.checks.clone().unwrap_or_default();
    if !privileged && input.gates.iter().any(|g| checks.owns(g.gate)) {
        return Err(ToolError::Forbidden(
            "Atlas Editor lance lui-même les vérifications du projet sur ta branche quand tu passes en review : ne déclare pas ces barrières".into(),
        ));
    }

    let patch = TaskPatch {
        stage: input.stage,
        flag: if input.clear_flag { Some(None) } else { input.flag.map(Some) },
        gates: input.gates.iter().map(|g| (g.gate, g.state)).collect(),
        spent_add: input.spent_add,
        budget_add: input.budget_add,
        agent: input.agent.or_else(|| match actor {
            Actor::Agent(name) if task.agent.is_none() => Some(name.clone()),
            _ => None,
        }),
        release_agent: input.release_agent,
        activity: input.activity,
        report: input.report.map(|r| clip_report(r.trim())).filter(|r| !r.is_empty()),
        closed: input.close.map(|why| why.trim().to_owned()),
        model: input.model,
        effort: input.effort,
        choice_why: if input.model.is_some() || input.effort.is_some() {
            input.choice_why.map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).or_else(|| (*actor == Actor::Human).then(|| "choisi par l’humain".to_owned()))
        } else {
            None
        },
    };
    require(patch != TaskPatch::default(), "rien à mettre à jour")?;
    Ok(Outcome {
        events: vec![EventKind::TaskUpdated { task: id, patch }],
        output: json!({ "task": id, "updated": true }),
    })
}

/// Un compte rendu de session gardé dans le journal : assez pour un audit
/// détaillé, borné pour que le journal reste léger.
pub const REPORT_CHARS: usize = 16_000;

fn clip_report(text: &str) -> String {
    if text.chars().count() <= REPORT_CHARS {
        text.to_owned()
    } else {
        text.chars().take(REPORT_CHARS).collect::<String>() + "

[… compte rendu coupé ; la suite est dans le journal de la session]"
    }
}

fn task_row(state: &ProjectState, t: &Task) -> Value {
    json!({
        "id": t.id,
        "intent": t.intent,
        "title": t.title,
        "role": t.role,
        "stage": t.stage,
        "flag": state.effective_flag(t),
        "lane": t.lane,
        "budget": t.budget_label(),
        "gates": t.gates,
        "agent": t.agent,
        "depends_on": t.depends_on,
        "touches": t.touches,
    })
}

fn tasks_list(state: &ProjectState, input: TasksList) -> Result<Outcome, ToolError> {
    let intent: Option<IntentId> = input.intent.as_deref().map(parse_id).transpose()?;
    let rows: Vec<Value> = state
        .tasks
        .values()
        .filter(|t| input.stage.is_none_or(|s| s == t.stage))
        .filter(|t| intent.is_none_or(|i| i == t.intent))
        .map(|t| task_row(state, t))
        .collect();
    Ok(Outcome::read(json!({ "tasks": rows })))
}

fn ask_human(state: &ProjectState, actor: &Actor, input: AskHuman, now: u64) -> Result<Outcome, ToolError> {
    if *actor == Actor::Human {
        return Err(ToolError::Forbidden("l’humain ne se pose pas de question à lui-même".into()));
    }
    let title = input.title.trim().to_owned();
    require(!title.is_empty(), "la décision n’a pas de titre")?;
    let task: Option<TaskId> = input.task.as_deref().map(parse_id).transpose()?;
    if let Some(task) = task {
        require(state.tasks.contains_key(&task), format!("{task} n’existe pas"))?;
    }
    let mut intent: Option<IntentId> = input.intent.as_deref().map(parse_id).transpose()?;
    if let Some(intent) = intent {
        require(state.intents.contains_key(&intent), format!("{intent} n’existe pas"))?;
    }
    if intent.is_none() {
        intent = task.and_then(|t| state.tasks.get(&t)).map(|t| t.intent);
    }

    let mut actions = input.actions;
    if input.choices.is_empty() && actions.is_empty() {
        actions = input.kind.default_actions();
    }
    if input.kind == DecisionKind::Question {
        require(
            input.choices.len() + actions.len() >= 2,
            "une question doit proposer au moins deux réponses (choices)",
        )?;
    }
    let mut seen = HashSet::new();
    for key in input.choices.iter().map(|c| c.key.as_str()).chain(actions.iter().map(|a| a.id.as_str())) {
        require(!key.trim().is_empty(), "une réponse n’a pas de clé")?;
        require(seen.insert(key), format!("la réponse « {key} » apparaît deux fois"))?;
    }

    let id = state.next_decision_id();
    let decision = Decision {
        id,
        kind: input.kind,
        title,
        body: input.body.filter(|b| !b.trim().is_empty()),
        task,
        intent,
        requested_by: actor.clone(),
        facts: input.facts,
        command: input.command,
        choices: input.choices,
        actions,
        created_at: now,
        resolution: None,
    };
    Ok(Outcome {
        events: vec![EventKind::DecisionRequested { decision }],
        output: json!({
            "decision": id,
            "status": "open",
            "next": format!("Appelle {DECISION_WAIT} avec \"decision\": \"{id}\" pour attendre la réponse."),
        }),
    })
}

fn decision_resolve(state: &ProjectState, actor: &Actor, input: DecisionResolve, now: u64) -> Result<Outcome, ToolError> {
    let id: DecisionId = parse_id(&input.decision)?;
    let decision = state.decisions.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(decision.is_open(), format!("{id} a déjà une réponse"))?;
    match actor {
        Actor::Human | Actor::System => {}
        Actor::Manager if decision.kind.is_permission() && decision.requested_by != Actor::System => {}
        Actor::Manager => {
            return Err(ToolError::Forbidden(format!(
                "{id} est une « {} » : elle revient à l’humain",
                decision.kind.label()
            )));
        }
        _ => return Err(ToolError::Forbidden("seuls l’humain et le manager répondent aux décisions".into())),
    }
    let answer = input.answer.trim().to_owned();
    let label = if answer == EXPIRED && *actor == Actor::System {
        "Close par Atlas Editor".to_owned()
    } else {
        decision
            .answer_label(&answer)
            .ok_or_else(|| ToolError::Invalid(format!("« {answer} » n’est pas une réponse proposée pour {id}")))?
            .to_owned()
    };
    let note = input.note.filter(|n| !n.trim().is_empty());
    // « Toujours » : la commande rejoint les réglages du projet.
    if answer == ALWAYS && *actor != Actor::Human {
        return Err(ToolError::Forbidden("autoriser une commande pour tout le projet revient à l’humain".into()));
    }
    let allowed = if answer == ALWAYS && decision.kind == DecisionKind::PermShell {
        let prefix = decision.command.as_deref().and_then(allowable_prefix).ok_or_else(|| {
            ToolError::Invalid("cette commande en enchaîne plusieurs : autorise-la une fois ou pour la session".into())
        })?;
        Some(state.policy.allowing(&prefix)).filter(|p| *p != state.policy)
    } else {
        None
    };

    let mut events = vec![EventKind::DecisionResolved {
        decision: id,
        resolution: Resolution { answer: answer.clone(), label: label.clone(), note: note.clone(), by: actor.clone(), at: now },
    }];
    let mut recorded = None;
    // Une réponse humaine à une question devient du savoir, relu par les agents suivants.
    if *actor == Actor::Human && decision.kind == DecisionKind::Question {
        let kid = state.next_knowledge_id();
        let mut body = format!("Réponse : {label}.");
        if let Some(choice) = decision.choices.iter().find(|c| c.key == answer).filter(|c| !c.text.is_empty()) {
            body.push_str(&format!(" {}", choice.text));
        }
        if let Some(note) = &note {
            body.push_str(&format!("\nPrécision : {note}"));
        }
        if let Some(context) = &decision.body {
            body.push_str(&format!("\nContexte : {context}"));
        }
        let mut entry = Knowledge::new(kid, KnowledgeKind::Decision, decision.title.clone(), body, Actor::Human, now);
        entry.source = Some(id);
        entry.task = decision.task;
        events.push(EventKind::KnowledgeRecorded { entry });
        recorded = Some(kid);
        // La question du manager sur une intention : sa réponse rejoint le fil,
        // et le manager reprend avec elle.
        if decision.requested_by == Actor::Manager
            && let Some(intent) = decision.intent.filter(|i| state.intents.contains_key(i))
        {
            let mut text = format!("{} → {label}", decision.title);
            if let Some(note) = &note {
                text.push_str(&format!(" ({note})"));
            }
            events.push(EventKind::IntentMessage { intent, message: Message { from: Actor::Human, text, at: now } });
        }
    }
    // « Continuer le jalon » sur une livraison : l'humain le dit dans le fil, le manager reprend.
    if *actor == Actor::Human
        && decision.kind == DecisionKind::Delivery
        && answer.starts_with("continue/")
        && let Some(intent) = decision.intent.filter(|i| state.intents.contains_key(i))
    {
        let mut text = "Continue le jalon : atteins les critères de sortie qui manquent.".to_owned();
        if let Some(note) = &note {
            text.push_str(&format!(" {note}"));
        }
        events.push(EventKind::IntentMessage { intent, message: Message { from: Actor::Human, text, at: now } });
    }
    if let Some(policy) = allowed {
        events.push(EventKind::PolicyChanged { policy });
    }
    Ok(Outcome {
        events,
        output: json!({ "decision": id, "answer": answer, "label": label, "knowledge": recorded }),
    })
}

fn decision_view(d: &Decision) -> Value {
    json!({
        "id": d.id,
        "kind": d.kind,
        "title": d.title,
        "task": d.task,
        "intent": d.intent,
        "status": if d.is_open() { "open" } else { "resolved" },
        "answer": d.resolution.as_ref().map(|r| json!({ "answer": r.answer, "label": r.label, "note": r.note, "by": r.by })),
    })
}

/// La tâche d'un agent d'après son nom (« t-5 », « relecture-t-5 » → T-5).
fn agent_task(actor: &Actor) -> Option<TaskId> {
    let Actor::Agent(name) = actor else { return None };
    name.rsplit_once("t-").and_then(|(_, n)| n.parse().ok()).map(TaskId)
}

fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut tags: Vec<String> = tags.into_iter().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
    tags.sort();
    tags.dedup();
    tags
}

fn knowledge_record(state: &ProjectState, actor: &Actor, input: KnowledgeRecord, now: u64) -> Result<Outcome, ToolError> {
    let title = input.title.trim().to_owned();
    let body = input.body.trim().to_owned();
    require(!title.is_empty() && !body.is_empty(), "une entrée de savoir a un titre et un texte")?;
    if input.kind == KnowledgeKind::Decision && *actor != Actor::Human {
        return Err(ToolError::Forbidden("une décision vient de l’humain : pose-lui la question (zyvro_ask_human)".into()));
    }
    if let Some(same) = kn::duplicate_of(&state.knowledge, &title) {
        return Err(ToolError::Invalid(format!(
            "existe déjà : {} « {} » ; corrige-la plutôt que d’en ajouter une autre",
            same.id, same.title
        )));
    }
    let id = state.next_knowledge_id();
    let mut entry = Knowledge::new(id, input.kind, title, body, actor.clone(), now);
    entry.tags = clean_tags(input.tags);
    entry.task = agent_task(actor);
    Ok(Outcome { events: vec![EventKind::KnowledgeRecorded { entry }], output: json!({ "knowledge": id }) })
}

/// L'entrée à changer, si cet acteur a le droit d'y toucher.
fn editable<'a>(state: &'a ProjectState, actor: &Actor, id: &str) -> Result<&'a Knowledge, ToolError> {
    let id: KnowledgeId = parse_id(id)?;
    let entry = state.knowledge.iter().find(|k| k.id == id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    if *actor == Actor::System {
        return Err(ToolError::Forbidden("le savoir est écrit par ceux qui l’apprennent".into()));
    }
    if entry.belongs_to_human() && *actor != Actor::Human {
        return Err(ToolError::Forbidden(format!(
            "{id} vient de l’humain : lui seul la change. Si elle te semble fausse, demande-lui (zyvro_ask_human)"
        )));
    }
    Ok(entry)
}

fn knowledge_update(state: &ProjectState, actor: &Actor, input: KnowledgeUpdate) -> Result<Outcome, ToolError> {
    let entry = editable(state, actor, &input.id)?;
    require(entry.is_active(), format!("{} est retirée", entry.id))?;
    let title = input.title.map(|t| t.trim().to_owned()).filter(|t| *t != entry.title);
    let body = input.body.map(|b| b.trim().to_owned()).filter(|b| *b != entry.body);
    let tags = input.tags.map(clean_tags).filter(|t| *t != entry.tags);
    require(title.as_ref().is_none_or(|t| !t.is_empty()) && body.as_ref().is_none_or(|b| !b.is_empty()), "un titre ou un texte vide")?;
    require(title.is_some() || body.is_some() || tags.is_some(), "rien ne change")?;
    let note = input.note.trim().to_owned();
    require(!note.is_empty(), "dis en une phrase ce qui change")?;
    let id = entry.id;
    Ok(Outcome {
        events: vec![EventKind::KnowledgeRevised { id, title, body, tags, note }],
        output: json!({ "knowledge": id, "revisions": entry.revisions + 1 }),
    })
}

fn knowledge_retire(state: &ProjectState, actor: &Actor, input: KnowledgeRetire, now: u64) -> Result<Outcome, ToolError> {
    let entry = editable(state, actor, &input.id)?;
    require(entry.is_active(), format!("{} est déjà retirée", entry.id))?;
    let reason = input.reason.trim().to_owned();
    require(!reason.is_empty(), "dis pourquoi elle ne vaut plus")?;
    let replaced_by: Option<KnowledgeId> = input.replaced_by.as_deref().map(parse_id).transpose()?;
    if let Some(other) = replaced_by {
        require(other != entry.id, "une entrée ne se remplace pas elle-même")?;
        require(state.knowledge.iter().any(|k| k.id == other && k.is_active()), format!("{other} n’existe pas ou est retirée"))?;
    }
    let id = entry.id;
    let retirement = Retirement { reason, replaced_by, by: actor.clone(), at: now };
    Ok(Outcome { events: vec![EventKind::KnowledgeRetired { id, retirement }], output: json!({ "knowledge": id, "retired": true }) })
}

fn knowledge_row(k: &Knowledge) -> Value {
    let mut row = json!({ "id": k.id, "kind": k.kind, "title": k.title, "body": k.body, "tags": k.tags, "by": k.by.label() });
    if let Some(source) = k.source {
        row["source"] = json!(source);
    }
    if let Some(task) = k.task {
        row["task"] = json!(task);
    }
    if let Some(r) = &k.retired {
        row["retired"] = json!({ "reason": r.reason, "replaced_by": r.replaced_by });
    }
    row
}

fn knowledge_search(state: &ProjectState, input: KnowledgeSearch) -> Outcome {
    let limit = input.limit.map_or(DEFAULT_SEARCH_LIMIT, |l| l.clamp(1, 50) as usize);
    let rows: Vec<Value> = kn::search(&state.knowledge, &input.query, 1, usize::MAX, input.include_retired)
        .into_iter()
        .filter(|(k, _)| input.kind.is_none_or(|kind| k.kind == kind))
        .take(limit)
        .map(|(k, _)| knowledge_row(k))
        .collect();
    let hint = if rows.is_empty() { Some("Rien de pertinent : ce que tu vas apprendre mérite peut-être d’être enregistré.") } else { None };
    Outcome::read(json!({ "results": rows, "hint": hint }))
}

fn project_status(state: &ProjectState) -> Outcome {
    let mut by_stage = serde_json::Map::new();
    for stage in Stage::ALL {
        let n = state.tasks_in(stage).count();
        if n > 0 {
            by_stage.insert(serde_json::to_value(stage).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(), n.into());
        }
    }
    Outcome::read(json!({
        "intents_open": state.open_intents().count(),
        "tasks": by_stage,
        "decisions_open": state.waiting_count(),
        "knowledge": state.knowledge.len(),
        "roadmap": state.roadmap.iter().filter(|m| m.is_open()).count(),
        "checks": state.checks,
        "policy": state.policy,
    }))
}

fn project_map_read(state: &ProjectState) -> Outcome {
    Outcome::read(match &state.project_map {
        Some(map) => json!({ "text": map.text, "version": map.version, "by": map.by.label(), "at": map.at, "note": map.note }),
        None => json!({ "text": null, "hint": "Pas encore de carte : écris-la avec zyvro_project_map_update après avoir exploré le dépôt." }),
    })
}

fn project_map_update(state: &ProjectState, actor: &Actor, input: ProjectMapUpdate, now: u64) -> Result<Outcome, ToolError> {
    if *actor == Actor::System {
        return Err(ToolError::Forbidden("la carte est écrite par ceux qui connaissent le code".into()));
    }
    let text = input.text.trim().to_owned();
    require(!text.is_empty(), "la carte est vide")?;
    let chars = text.chars().count();
    require(
        chars <= MAP_MAX_CHARS,
        format!("carte trop longue ({chars} caractères, {MAP_MAX_CHARS} au plus) : garde l’essentiel, elle est lue à chaque lancement d’agent"),
    )?;
    require(state.project_map.as_ref().is_none_or(|m| m.text != text), "la carte n’a pas changé")?;
    let note = Some(input.note.trim().to_owned()).filter(|n| !n.is_empty());
    let version = state.project_map.as_ref().map_or(1, |m| m.version + 1);
    let map = ProjectMap { text, by: actor.clone(), at: now, note, version };
    Ok(Outcome { events: vec![EventKind::ProjectMapUpdated { map }], output: json!({ "version": version }) })
}

// ---------------------------------------------------------------- feuille de route

/// Une étape à laquelle rattacher une intention : elle existe et n'est pas écartée.
fn linkable(state: &ProjectState, raw: &str) -> Result<MilestoneId, ToolError> {
    let id: MilestoneId = parse_id(raw)?;
    let m = state.milestone(id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    require(m.status != MilestoneStatus::Dropped, format!("{id} est écartée de la feuille de route"))?;
    Ok(id)
}

fn clean_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn check_len(text: &str, max: usize, what: &str) -> Result<(), ToolError> {
    let n = text.chars().count();
    require(n <= max, format!("{what} trop long ({n} caractères, {max} au plus)"))
}

/// Où placer une étape : juste après `after`, qui doit être dans le même horizon.
fn anchor(state: &ProjectState, raw: &str, horizon: Horizon, id: Option<MilestoneId>) -> Result<Option<MilestoneId>, ToolError> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let after: MilestoneId = parse_id(raw)?;
    require(Some(after) != id, "une étape ne se place pas après elle-même")?;
    let m = state.milestone(after).ok_or_else(|| ToolError::NotFound(after.to_string()))?;
    require(m.horizon == horizon, format!("{after} est en « {} », pas en « {} »", m.horizon.label(), horizon.label()))?;
    Ok(Some(after))
}

fn milestone_row(state: &ProjectState, m: &Milestone) -> Value {
    let intents: Vec<Value> = m
        .intents
        .iter()
        .map(|id| match state.intents.get(id) {
            Some(i) => json!({ "id": id, "title": i.title(), "status": i.status }),
            None => {
                let title = state.chapters.get(id).map(|c| c.title.clone()).unwrap_or_default();
                json!({ "id": id, "title": title, "status": "archived" })
            }
        })
        .collect();
    let criteria: Vec<Value> =
        m.criteria.iter().enumerate().map(|(i, c)| json!({ "n": i + 1, "text": c.text, "met": c.met, "evidence": c.evidence })).collect();
    let mut row = json!({
        "id": m.id, "title": m.title, "goal": m.goal, "scope": m.scope, "criteria": criteria, "depends_on": m.depends_on,
        "horizon": m.horizon, "status": m.status, "phase": state.milestone_phase(m).label(), "by": m.by.label(),
        "intents": intents,
    });
    if let Some(c) = &m.closed {
        row["closed"] = json!({ "by": c.by.label(), "reason": c.reason });
    }
    row
}

fn roadmap_read(state: &ProjectState, input: RoadmapRead) -> Outcome {
    let rows = |horizon: Horizon| -> Vec<Value> {
        rm::in_horizon(&state.roadmap, horizon).filter(|m| m.status == MilestoneStatus::Active).map(|m| milestone_row(state, m)).collect()
    };
    let proposed: Vec<Value> = state.roadmap.iter().filter(|m| m.status == MilestoneStatus::Proposed).map(|m| milestone_row(state, m)).collect();
    let mut out = json!({ "now": rows(Horizon::Now), "next": rows(Horizon::Next), "later": rows(Horizon::Later), "proposed": proposed });
    if input.include_closed {
        out["closed"] = state.roadmap.iter().filter(|m| !m.is_open()).map(|m| milestone_row(state, m)).collect();
    }
    if state.roadmap.is_empty() {
        out["hint"] = json!("Pas encore de feuille de route : l’humain écrit ses jalons ; le manager peut en proposer (zyvro_roadmap_add).");
    }
    Outcome::read(out)
}

/// Les critères de sortie, nettoyés et bornés.
fn clean_criteria(raw: &[String]) -> Result<Vec<String>, ToolError> {
    let list: Vec<String> = raw.iter().map(|c| clean_line(c.trim_start_matches(|ch: char| ch == '-' || ch == '*' || ch.is_whitespace()))).filter(|c| !c.is_empty()).collect();
    require(!list.is_empty(), "un jalon a au moins un critère de sortie vérifiable (criteria)")?;
    require(list.len() <= MAX_CRITERIA, format!("{} critères, {MAX_CRITERIA} au plus : un jalon trop gros se découpe en deux", list.len()))?;
    for c in &list {
        check_len(c, CRITERION_MAX_CHARS, "critère")?;
    }
    Ok(list)
}

/// Les jalons dont `id` dépendra : ils existent, ne sont pas écartés, et ne font pas de cycle.
fn clean_deps(state: &ProjectState, raw: &[String], id: MilestoneId) -> Result<Vec<MilestoneId>, ToolError> {
    let mut deps: Vec<MilestoneId> = Vec::new();
    for r in raw.iter().filter(|r| !r.trim().is_empty()) {
        let d: MilestoneId = parse_id(r)?;
        require(d != id, "un jalon ne dépend pas de lui-même")?;
        let m = state.milestone(d).ok_or_else(|| ToolError::NotFound(d.to_string()))?;
        require(m.status != MilestoneStatus::Dropped, format!("{d} est écarté"))?;
        if !deps.contains(&d) {
            deps.push(d);
        }
    }
    require(!rm::would_cycle(&state.roadmap, id, &deps), "ces dépendances feraient un cycle")?;
    Ok(deps)
}

fn roadmap_add(state: &ProjectState, actor: &Actor, input: RoadmapAdd, now: u64) -> Result<Outcome, ToolError> {
    let status = match actor {
        Actor::Human => MilestoneStatus::Active,
        Actor::Manager => MilestoneStatus::Proposed,
        _ => return Err(ToolError::Forbidden("la feuille de route est celle de l’humain ; seul le manager peut lui proposer un jalon".into())),
    };
    let title = clean_line(&input.title);
    let goal = input.goal.trim().to_owned();
    let scope = input.scope.trim().to_owned();
    require(!title.is_empty(), "un jalon a un titre")?;
    check_len(&title, TITLE_MAX_CHARS, "titre")?;
    check_len(&goal, GOAL_MAX_CHARS, "objectif")?;
    check_len(&scope, SCOPE_MAX_CHARS, "périmètre")?;
    require(*actor == Actor::Human || !goal.is_empty(), "dis ce que le jalon apporte (goal)")?;
    let criteria = clean_criteria(&input.criteria)?;
    if let Some(same) = rm::duplicate_of(&state.roadmap, &title) {
        return Err(ToolError::Invalid(format!("existe déjà : {} « {} » ({})", same.id, same.title, same.status.label())));
    }
    let id = state.next_milestone_id();
    let depends_on = clean_deps(state, &input.depends_on, id)?;
    let after = input.after.as_deref().map(|a| anchor(state, a, input.horizon, None)).transpose()?.flatten();
    let milestone = Milestone {
        id,
        title,
        goal,
        scope,
        criteria: criteria.into_iter().map(Criterion::new).collect(),
        depends_on,
        horizon: input.horizon,
        status,
        by: actor.clone(),
        at: now,
        intents: Vec::new(),
        progress: Vec::new(),
        closed: None,
        revisions: 0,
    };
    let mut events = vec![EventKind::MilestoneAdded { milestone }];
    if let Some(after) = after {
        events.push(EventKind::MilestoneMoved { id, horizon: input.horizon, after: Some(after) });
    }
    Ok(Outcome { events, output: json!({ "milestone": id, "status": status }) })
}

fn roadmap_update(state: &ProjectState, actor: &Actor, input: RoadmapUpdate) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::Manager | Actor::System) {
        return Err(ToolError::Forbidden("la feuille de route est tenue par l’humain et le manager".into()));
    }
    let id: MilestoneId = parse_id(&input.milestone)?;
    let m = state.milestone(id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    let human = *actor == Actor::Human;
    let system = *actor == Actor::System;
    // Le manager ne réécrit, ne déplace ou ne retire que ses propositions encore en attente.
    let own_proposal = *actor == Actor::Manager && m.by == Actor::Manager && m.status == MilestoneStatus::Proposed;
    // Atlas Editor ne fait que dire un jalon atteint, quand l'humain valide sa livraison.
    if system && (input.status != Some(MilestoneStatus::Reached) || input.title.is_some() || input.criteria.is_some() || !input.checks.is_empty()) {
        return Err(ToolError::Forbidden("Atlas Editor ne fait que dire un jalon atteint, à la validation de sa livraison".into()));
    }
    let mut events = Vec::new();

    let title = input.title.as_deref().map(clean_line).filter(|t| *t != m.title);
    let goal = input.goal.as_deref().map(|g| g.trim().to_owned()).filter(|g| *g != m.goal);
    let scope = input.scope.as_deref().map(|g| g.trim().to_owned()).filter(|g| *g != m.scope);
    let criteria = input.criteria.as_deref().map(clean_criteria).transpose()?.filter(|c| c.iter().ne(m.criteria.iter().map(|o| &o.text)));
    let depends_on = input.depends_on.as_deref().map(|d| clean_deps(state, d, id)).transpose()?.filter(|d| *d != m.depends_on);
    if title.is_some() || goal.is_some() || scope.is_some() || criteria.is_some() || depends_on.is_some() {
        if !(human || own_proposal) {
            return Err(ToolError::Forbidden(format!(
                "{id} est dans la feuille de route de l’humain : lui seul le réécrit ; constate plutôt ses critères (checks)"
            )));
        }
        require(title.as_ref().is_none_or(|t| !t.is_empty()), "un jalon a un titre")?;
        if let Some(t) = &title {
            check_len(t, TITLE_MAX_CHARS, "titre")?;
        }
        if let Some(g) = &goal {
            check_len(g, GOAL_MAX_CHARS, "objectif")?;
        }
        if let Some(g) = &scope {
            check_len(g, SCOPE_MAX_CHARS, "périmètre")?;
        }
        let note = input.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("réécrit").to_owned();
        events.push(EventKind::MilestoneRevised { id, title, goal, scope, criteria, depends_on, note });
    }

    if input.horizon.is_some() || input.after.is_some() {
        if !(human || own_proposal) {
            return Err(ToolError::Forbidden(format!("seul l’humain range {id} dans sa feuille de route")));
        }
        let horizon = input.horizon.unwrap_or(m.horizon);
        let after = match input.after.as_deref() {
            Some(raw) => anchor(state, raw, horizon, Some(id))?,
            // Vers un autre horizon sans place donnée : à la fin.
            None if horizon != m.horizon => rm::in_horizon(&state.roadmap, horizon).last().map(|last| last.id),
            None => None,
        };
        let moved = horizon != m.horizon || input.after.is_some();
        if moved {
            events.push(EventKind::MilestoneMoved { id, horizon, after });
        }
    }

    let intent: Option<IntentId> = input.intent.as_deref().map(parse_id).transpose()?;
    if let Some(i) = intent {
        require(state.intents.contains_key(&i) || state.chapters.contains_key(&i), format!("{i} n’existe pas"))?;
    }
    if !input.checks.is_empty() {
        require(m.status != MilestoneStatus::Dropped, format!("{id} est écarté"))?;
        let n = m.criteria.len() as u32;
        let mut checks = Vec::new();
        for c in input.checks {
            require(c.criterion >= 1 && c.criterion <= n, format!("{id} a {n} critère(s) : pas de critère {}", c.criterion))?;
            let evidence = clean_line(&c.evidence);
            check_len(&evidence, EVIDENCE_MAX_CHARS, "constat")?;
            checks.push(CriterionCheck { criterion: c.criterion, met: c.met, evidence });
        }
        events.push(EventKind::MilestoneChecked { id, intent, checks });
    }

    if let Some(text) = input.progress.as_deref().map(clean_line).filter(|t| !t.is_empty()) {
        require(m.status != MilestoneStatus::Dropped, format!("{id} est écarté"))?;
        check_len(&text, PROGRESS_MAX_CHARS, "avancement")?;
        events.push(EventKind::MilestoneProgress { id, intent, text });
    }

    if let Some(status) = input.status.filter(|s| *s != m.status) {
        let reason = input.reason.as_deref().map(clean_line).filter(|r| !r.is_empty());
        let allowed = match (m.status, status) {
            // Garder une proposition, écarter, rouvrir : l'humain.
            (_, MilestoneStatus::Active) | (_, MilestoneStatus::Proposed) => human && status == MilestoneStatus::Active,
            (_, MilestoneStatus::Dropped) => human || own_proposal,
            // Atteint : l'humain, ou Atlas Editor quand il valide une livraison qui remplit tous les critères.
            (_, MilestoneStatus::Reached) => human || (system && m.status == MilestoneStatus::Active),
        };
        if !allowed {
            return Err(ToolError::Forbidden(if status == MilestoneStatus::Reached {
                format!("{id} est atteint quand l’humain valide une livraison qui remplit tous ses critères : constate-les (checks)")
            } else {
                format!("{id} : passer de « {} » à « {} » revient à l’humain ; si c’est le cas, dis-le-lui", m.status.label(), status.label())
            }));
        }
        events.push(EventKind::MilestoneStatusChanged { id, status, reason });
    }

    require(!events.is_empty(), "rien ne change")?;
    Ok(Outcome { events, output: json!({ "milestone": id }) })
}

fn checks_set(actor: &Actor, input: Checks) -> Result<Outcome, ToolError> {
    if !matches!(actor, Actor::Human | Actor::System) {
        return Err(ToolError::Forbidden("seul l’humain choisit les commandes qu’Atlas Editor exécute".into()));
    }
    let checks = input.normalized();
    let output = json!({ "checks": checks });
    Ok(Outcome { events: vec![EventKind::ChecksConfigured { checks }], output })
}

fn review_submit(state: &ProjectState, actor: &Actor, input: ReviewSubmit, now: u64) -> Result<Outcome, ToolError> {
    let Actor::Agent(name) = actor else {
        return Err(ToolError::Forbidden("seul l’agent relecteur rend une relecture".into()));
    };
    let id: TaskId = parse_id(&input.task)?;
    let task = state.tasks.get(&id).ok_or_else(|| ToolError::NotFound(id.to_string()))?;
    if task.agent.as_deref() == Some(name.as_str()) {
        return Err(ToolError::Forbidden("une session ne relit pas son propre travail".into()));
    }
    require(
        task.stage == Stage::Review && task.gates.get(GateKind::Review) == GateState::Running,
        format!("aucune relecture n’est demandée pour {id}"),
    )?;
    let summary = input.summary.trim().to_owned();
    require(!summary.is_empty(), "le résumé est vide")?;
    require(
        input.verdict == Verdict::Approve || !input.findings.is_empty(),
        "« changes » demande au moins un point précis",
    )?;
    let passed = input.verdict == Verdict::Approve;
    let review = AgentReview { by: name.clone(), verdict: input.verdict, summary, findings: input.findings, at: now };
    Ok(Outcome {
        events: vec![
            EventKind::ReviewSubmitted { task: id, review },
            EventKind::TaskUpdated {
                task: id,
                // L'activité reste le compte rendu de la session ; l'avis du relecteur est à part.
                patch: TaskPatch {
                    gates: vec![(GateKind::Review, if passed { GateState::Passed } else { GateState::Failed })],
                    ..Default::default()
                },
            },
        ],
        output: json!({ "task": id, "recorded": true }),
    })
}

fn autopilot(state: &ProjectState, actor: &Actor, input: AutopilotInput, now: u64) -> Result<Outcome, ToolError> {
    match input.action.as_str() {
        "start" => {
            if *actor != Actor::Human {
                return Err(ToolError::Forbidden("seul l’humain lance le pilote automatique".into()));
            }
            require(state.autopilot.is_none(), "le pilote automatique tourne déjà")?;
            let budget = input.budget.ok_or_else(|| ToolError::BadArguments("donne un budget (budget, en % de la semaine Claude)".into()))?;
            require((1..=50).contains(&budget), "un budget de 1 à 50 % de la semaine")?;
            require(input.until.is_none_or(|u| u > now), "l’heure d’arrêt est déjà passée")?;
            require(crate::autopilot::has_work(state), format!("le pilote n’aurait rien à faire : {}", crate::autopilot::idle_reason(state)))?;
            Ok(Outcome { events: vec![EventKind::AutopilotStarted { budget, until: input.until }], output: json!({ "autopilot": "started", "budget": budget, "until": input.until }) })
        }
        "stop" => {
            if !matches!(actor, Actor::Human | Actor::System) {
                return Err(ToolError::Forbidden("le pilote automatique revient à l’humain".into()));
            }
            require(state.autopilot.is_some(), "le pilote automatique ne tourne pas")?;
            let reason = input.reason.filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "à ta demande".to_owned());
            Ok(Outcome { events: vec![EventKind::AutopilotStopped { reason }], output: json!({ "autopilot": "stopped" }) })
        }
        other => Err(ToolError::BadArguments(format!("action « {other} » : start ou stop"))),
    }
}

fn report_read(state: &ProjectState, input: ReportInput, now: u64) -> Outcome {
    let hours = input.hours.unwrap_or(12).clamp(1, 168);
    let rates = crate::budget::Rates::of(&state.costs);
    let r = crate::report::report(state, now.saturating_sub(hours * 3_600_000), now, &rates);
    Outcome::read(json!({
        "hours": hours,
        "headline": r.headline(),
        "delivered": r.delivered.iter().map(|(i, t)| json!({ "intent": i, "title": t })).collect::<Vec<_>>(),
        "milestones_reached": r.reached.iter().map(|(m, t)| json!({ "milestone": m, "title": t })).collect::<Vec<_>>(),
        "merged": r.merged.iter().map(|(t, title, i)| json!({ "task": t, "title": title, "intent": i })).collect::<Vec<_>>(),
        "pushed": r.pushed.iter().map(|(i, text)| json!({ "intent": i, "text": text })).collect::<Vec<_>>(),
        "stopped": r.stopped.iter().map(|(d, k, t)| json!({ "decision": d, "kind": k, "title": t })).collect::<Vec<_>>(),
        "waiting_decisions": r.waiting,
        "notices": r.notices.iter().map(|(_, t)| t).collect::<Vec<_>>(),
        "agent_runs": r.runs,
        "spent": r.spent.label(&rates),
        "costliest": r.costliest.iter().map(|(i, t, share)| json!({ "intent": i, "title": t, "spent": share.label(&rates) })).collect::<Vec<_>>(),
    }))
}

fn costs(state: &ProjectState, input: Costs, now: u64) -> Outcome {
    let ledger = &state.costs;
    let totals = |t: crate::cost::Totals| {
        json!({
            "runs": t.runs,
            "tokens": t.tokens.billable(),
            "cache_read_tokens": t.tokens.cache_read,
            "claude_tokens": t.claude_tokens,
            "codex_tokens": t.codex_tokens,
            "api_equivalent_usd": t.cost_cents as f64 / 100.0,
        })
    };
    let limits: Vec<Value> = ledger
        .limits
        .values()
        .filter(|l| l.current(now))
        .map(|l| {
            json!({
                "provider": l.provider,
                "window": l.window,
                "percent": l.percent,
                "status": l.status,
                "resets_in_hours": l.resets_at.map(|r| r.saturating_sub(now) / 3_600_000),
                "exhausted": l.exhausted(),
            })
        })
        .collect();
    let mut output = json!({
        "note": "« tokens » compte tout sauf les relectures de cache. Les limites viennent du dernier lancement ; Codex ne rapporte pas les siennes.",
        "today": totals(ledger.since(now, 1)),
        "last_7_days": totals(ledger.since(now, 7)),
        "last_30_days": totals(ledger.since(now, 30)),
        "limits": limits,
    });
    // Les intentions en cours et leur plafond, en part des limites.
    let rates = crate::budget::Rates::of(ledger);
    let intents: Vec<Value> = state
        .intents
        .values()
        .filter(|i| !i.status.is_closed())
        .map(|i| {
            let spent = crate::budget::Share::of(&crate::budget::spent(state, i.id), &rates);
            json!({
                "intent": i.id,
                "title": i.title(),
                "spent": spent.label(&rates),
                "claude_week_percent": (spent.claude * 10.0).round() / 10.0,
                "cap_percent": i.budget.map(|b| b.cap),
                "cap_reached": i.budget.is_some_and(|b| b.reached()),
            })
        })
        .collect();
    if !intents.is_empty() {
        output["intents"] = Value::Array(intents);
    }
    if input.by_task {
        let mut tasks: Vec<_> = ledger.tasks.iter().collect();
        tasks.sort_by_key(|(_, t)| std::cmp::Reverse(t.tokens.billable()));
        output["tasks"] = tasks
            .into_iter()
            .take(30)
            .map(|(id, t)| {
                let task = state.tasks.get(id);
                json!({
                    "task": id,
                    "title": task.map(|t| t.title.as_str()),
                    "runs": t.runs,
                    "tokens": t.tokens.billable(),
                    "budget": task.map(|t| t.budget_label()),
                })
            })
            .collect();
    }
    Outcome::read(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;

    /// Exécute et applique, comme le moteur.
    fn run(state: &mut ProjectState, actor: Actor, tool: &str, input: Value) -> Result<Value, ToolError> {
        let now = 1_000 + state.seq;
        let outcome = execute(state, &actor, tool, input, now)?;
        for kind in outcome.events {
            let event = Event { seq: state.seq + 1, at: now, actor: actor.clone(), tool: Some(tool.into()), kind };
            state.apply(&event);
        }
        Ok(outcome.output)
    }

    fn planned_state() -> ProjectState {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Streaming de textures" })).unwrap();
        run(
            &mut s,
            Actor::Manager,
            PLAN_COMMIT,
            json!({
                "intent": "I-1",
                "tasks": [
                    { "key": "queue", "title": "File d’E/S asynchrone", "brief": "…", "role": "implementer", "budget": 800000 },
                    { "key": "tests", "title": "Tests de charge", "brief": "…", "role": "implementer", "lane": "api", "budget": 400, "depends_on": ["queue"] }
                ]
            }),
        )
        .unwrap();
        run(&mut s, Actor::Human, PLAN_LAUNCH, json!({ "intent": "I-1" })).unwrap();
        s
    }

    #[test]
    fn a_new_intention_takes_the_default_cap_and_only_the_human_moves_it() {
        let mut s = planned_state();
        assert_eq!(s.intents[&IntentId(1)].budget, Some(IntentBudget { cap: crate::budget::DEFAULT_CAP, reached_at: None }));
        let manager = run(&mut s, Actor::Manager, INTENT_BUDGET, json!({ "intent": "I-1", "cap": 50 }));
        assert!(matches!(manager, Err(ToolError::Forbidden(_))));
        assert!(run(&mut s, Actor::Human, INTENT_BUDGET, json!({ "intent": "I-1", "cap": 10 })).is_err(), "déjà ce plafond");
        s.apply(&Event { seq: s.seq + 1, at: 77, actor: Actor::System, tool: None, kind: EventKind::IntentBudgetReached { intent: IntentId(1), percent: 10.2 } });
        assert!(crate::budget::reached(&s, IntentId(1)));
        // Le même plafond, redonné, lève l'arrêt ; un plus haut aussi.
        run(&mut s, Actor::Human, INTENT_BUDGET, json!({ "intent": "I-1", "cap": 15 })).unwrap();
        assert!(!crate::budget::reached(&s, IntentId(1)));
        assert_eq!(crate::budget::cap(&s, IntentId(1)), 15);
        run(&mut s, Actor::Human, POLICY_SET, json!({ "intent_cap": 0 })).unwrap();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Sans plafond" })).unwrap();
        assert_eq!(s.intents[&IntentId(2)].budget, None);
        let costs = run(&mut s, Actor::Manager, COSTS, json!({})).unwrap();
        assert_eq!(costs["intents"][0]["cap_percent"], 15);
        assert_eq!(costs["intents"][1]["cap_percent"], Value::Null);
    }

    #[test]
    fn the_thread_goes_to_the_manager_and_comes_back() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Ajoute les pluriels manquants" })).unwrap();
        let intent = &s.intents[&IntentId(1)];
        assert_eq!(intent.messages.len(), 1, "l’intention est le premier message");
        assert!(intent.awaits_manager());
        // Le manager lit le fil, puis répond par une question.
        s.apply(&Event { seq: s.seq + 1, at: 2, actor: Actor::System, tool: None, kind: EventKind::IntentRead { intent: IntentId(1), upto: 1 } });
        assert!(!s.intents[&IntentId(1)].awaits_manager());
        let ask = json!({ "kind": "question", "title": "Gallois : catégorie zero ?", "intent": "I-1",
            "choices": [{ "key": "1", "label": "Ajouter zero" }, { "key": "2", "label": "Replier sur other" }] });
        run(&mut s, Actor::Manager, ASK_HUMAN, ask).unwrap();
        assert_eq!(s.decisions[&DecisionId(1)].intent, Some(IntentId(1)));
        // La réponse de l'humain rejoint le fil : le manager reprend.
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "2" })).unwrap();
        let intent = &s.intents[&IntentId(1)];
        assert_eq!(intent.messages.last().map(|m| m.text.as_str()), Some("Gallois : catégorie zero ? → Replier sur other"));
        assert!(intent.awaits_manager());
        // Les sessions n'écrivent pas dans le fil.
        let session = run(&mut s, Actor::Agent("t-1".into()), INTENT_MESSAGE, json!({ "intent": "I-1", "text": "coucou" }));
        assert!(matches!(session, Err(ToolError::Forbidden(_))));
    }

    #[test]
    fn the_manager_names_an_intent_but_never_over_the_human() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "les recentes modifications on casser le menu de hollowfield" })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].title(), "Les recentes modifications on casser le menu de hollowfield");
        // Sa première réponse donne un titre à l'intention sans nom.
        let out = run(&mut s, Actor::Manager, INTENT_MESSAGE, json!({ "intent": "I-1", "text": "Je regarde.", "title": "Corriger le menu Hollowfield." })).unwrap();
        assert_eq!(out["title"], "Corriger le menu Hollowfield");
        let i = &s.intents[&IntentId(1)];
        assert_eq!((i.title(), i.named_by.clone(), i.messages.len()), ("Corriger le menu Hollowfield".to_owned(), Some(Actor::Manager), 2));
        // Il peut se corriger tant que l'humain n'a rien dit.
        run(&mut s, Actor::Manager, INTENT_UPDATE, json!({ "intent": "I-1", "title": "Réparer le menu Hollowfield" })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].title(), "Réparer le menu Hollowfield");
        // L'humain renomme, titre seul : le statut ne change pas.
        let out = run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "title": "  Menu   Hollowfield " })).unwrap();
        assert_eq!((out["title"].as_str(), out["status"].as_str()), (Some("Menu Hollowfield"), Some("open")));
        assert_eq!(s.intents[&IntentId(1)].status, IntentStatus::Open);
        // Le manager ne l'écrase plus : refusé par l'outil, ignoré dans sa réponse.
        let over = run(&mut s, Actor::Manager, INTENT_UPDATE, json!({ "intent": "I-1", "title": "Autre chose" }));
        assert!(matches!(over, Err(ToolError::Forbidden(_))), "{over:?}");
        run(&mut s, Actor::Manager, INTENT_MESSAGE, json!({ "intent": "I-1", "text": "C’est corrigé.", "title": "Autre chose" })).unwrap();
        let i = &s.intents[&IntentId(1)];
        assert_eq!((i.title(), i.messages.len()), ("Menu Hollowfield".to_owned(), 3));
        // Ni les sessions ni Atlas Editor ne nomment ; un titre vide est refusé.
        let session = run(&mut s, Actor::Agent("t-1".into()), INTENT_UPDATE, json!({ "intent": "I-1", "title": "x y z" }));
        assert!(matches!(session, Err(ToolError::Forbidden(_))));
        let system = run(&mut s, Actor::System, INTENT_UPDATE, json!({ "intent": "I-1", "title": "x y z" }));
        assert!(matches!(system, Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "title": " « » " })), Err(ToolError::Invalid(_))));
        assert!(matches!(run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1" })), Err(ToolError::Invalid(_))));
        assert!(run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "title": "Menu Hollowfield" })).is_err(), "rien ne change");
        // Titre et statut ensemble.
        run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "title": "Menu pause", "status": "dropped" })).unwrap();
        let i = &s.intents[&IntentId(1)];
        assert_eq!((i.title(), i.status), ("Menu pause".to_owned(), IntentStatus::Dropped));
        // La liste des intentions donne le titre.
        assert_eq!(run(&mut s, Actor::Manager, INTENTS_LIST, json!({})).unwrap()["intents"][0]["title"], "Menu pause");
    }

    #[test]
    fn a_rename_survives_the_journal() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Tests des pluriels" })).unwrap();
        run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "title": "Tests des règles de pluriel" })).unwrap();
        let line = serde_json::to_string(&Event {
            seq: 3,
            at: 3,
            actor: Actor::Human,
            tool: Some(INTENT_UPDATE.into()),
            kind: EventKind::IntentRenamed { intent: IntentId(1), name: "Tests des règles de pluriel".into() },
        })
        .unwrap();
        assert!(line.contains(r#""type":"intent_renamed","intent":"I-1","name":"Tests des règles de pluriel""#), "{line}");
        // Rejoué, avec et sans renommage.
        let submitted = r#"{"seq":1,"at":1,"actor":"human","tool":"zyvro_intent_submit","type":"intent_submitted","intent":{"id":"I-1","text":"Tests des pluriels","author":"human","status":"open","created_at":1}}"#;
        let replay = |lines: &[&str]| {
            let mut state = ProjectState::default();
            for l in lines {
                state.apply(&serde_json::from_str::<Event>(l).unwrap());
            }
            state
        };
        let old = replay(&[submitted]);
        let i = &old.intents[&IntentId(1)];
        assert_eq!((i.name.as_deref(), i.named_by.as_ref(), i.title()), (None, None, "Tests des pluriels".to_owned()));
        let renamed = replay(&[submitted, &line]);
        let i = &renamed.intents[&IntentId(1)];
        assert_eq!((i.title(), i.named_by.clone()), ("Tests des règles de pluriel".to_owned(), Some(Actor::Human)));
        assert_eq!(i.name, s.intents[&IntentId(1)].name, "comme l’outil l’a appliqué");
    }

    #[test]
    fn a_journal_from_before_the_thread_does_not_wake_the_manager() {
        // Comme le journal de kage : une intention, puis un plan engagé directement.
        let mut s = ProjectState::default();
        let legacy = |seq: u64, kind: EventKind| Event { seq, at: seq, actor: Actor::Manager, tool: None, kind };
        let intent = Intent {
            id: IntentId(1),
            text: "Tests des pluriels".into(),
            author: Actor::Human,
            status: IntentStatus::Open,
            created_at: 1,
            tasks: Vec::new(),
            messages: Vec::new(),
            manager_read: 0,
            finished_at: None,
            name: None,
            named_by: None,
            milestone: None,
            budget: None,
        };
        s.apply(&legacy(1, EventKind::IntentSubmitted { intent }));
        assert!(s.intents[&IntentId(1)].awaits_manager(), "une intention ouverte attend toujours le manager");
        let mut task = planned_state().tasks[&TaskId(1)].clone();
        task.stage = Stage::Ready;
        s.apply(&legacy(2, EventKind::PlanCommitted { intent: IntentId(1), tasks: vec![task], proposed: false, replaces: Vec::new() }));
        let i = &s.intents[&IntentId(1)];
        assert_eq!((i.status, i.messages.len(), i.awaits_manager()), (IntentStatus::Planned, 1, false));
    }

    #[test]
    fn a_new_plan_replaces_only_what_was_not_launched() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        let task = |key: &str| json!({ "key": key, "title": key, "brief": "…", "role": "implementer", "budget": 200000 });
        run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a"), task("b")] })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].status, IntentStatus::Proposed);
        assert!(s.tasks.values().all(|t| t.stage == Stage::Draft), "proposées, pas lancées");
        // L'humain demande un ajustement : le nouveau plan remplace l'ancien.
        let replaced = run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a2")] })).unwrap();
        assert_eq!(replaced["replaced"], json!(["T-1", "T-2"]));
        assert_eq!(s.intents[&IntentId(1)].tasks, vec![TaskId(3)]);
        assert!(run(&mut s, Actor::Manager, PLAN_LAUNCH, json!({ "intent": "I-1" })).is_err(), "c’est l’humain qui lance");
        run(&mut s, Actor::Human, PLAN_LAUNCH, json!({ "intent": "I-1" })).unwrap();
        assert_eq!((s.intents[&IntentId(1)].status, s.tasks[&TaskId(3)].stage), (IntentStatus::Planned, Stage::Ready));
        // Une suite sur une intention lancée : proposée à son tour, sans toucher au reste.
        run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("c")] })).unwrap();
        assert_eq!(s.tasks[&TaskId(3)].stage, Stage::Ready);
        assert_eq!(s.tasks[&TaskId(4)].stage, Stage::Draft);
        assert_eq!(s.intents[&IntentId(1)].status, IntentStatus::Planned);
        // Une tâche lancée qu'aucune session n'a prise se remplace en la nommant…
        let revised = json!({ "intent": "I-1", "tasks": [task("a3"), task("c")], "replaces": ["T-3"] });
        run(&mut s, Actor::Manager, PLAN_COMMIT, revised).unwrap();
        assert!(!s.tasks.contains_key(&TaskId(3)) && !s.tasks.contains_key(&TaskId(4)));
        assert_eq!(s.intents[&IntentId(1)].tasks, vec![TaskId(5), TaskId(6)]);
        // … mais plus une fois commencée.
        run(&mut s, Actor::Human, PLAN_LAUNCH, json!({ "intent": "I-1" })).unwrap();
        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-5", "stage": "running", "agent": "t-5" })).unwrap();
        let late = json!({ "intent": "I-1", "tasks": [task("a4")], "replaces": ["T-5"] });
        assert!(matches!(run(&mut s, Actor::Manager, PLAN_COMMIT, late), Err(ToolError::Invalid(_))));
    }

    #[test]
    fn always_allowing_a_command_goes_to_the_policy() {
        let mut s = planned_state();
        let ask = |cmd: &str| json!({ "kind": "perm_shell", "title": "Lancer", "task": "T-1", "command": cmd });
        run(&mut s, Actor::Agent("t-1".into()), ASK_HUMAN, ask("cargo clippy -p kage_i18n -- -D warnings")).unwrap();
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "always" })).unwrap();
        assert_eq!(s.policy.allowed_commands, vec!["cargo clippy".to_owned()]);
        run(&mut s, Actor::Agent("t-1".into()), ASK_HUMAN, ask("cargo test && rm -rf target")).unwrap();
        let chained = run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-2", "answer": "always" }));
        assert!(matches!(chained, Err(ToolError::Invalid(_))));
        // Les réglages restent à l'humain.
        assert!(run(&mut s, Actor::Manager, POLICY_SET, json!({ "auto_merge": false })).is_err());
        run(&mut s, Actor::Human, POLICY_SET, json!({ "auto_merge": false, "pause_at": 99 })).unwrap();
        assert_eq!((s.policy.auto_merge, s.policy.pause_at), (false, 99));
        assert_eq!(s.policy.manager, crate::cost::Provider::Codex, "Codex reste le manager par défaut");
        run(&mut s, Actor::Human, POLICY_SET, json!({ "manager": "claude" })).unwrap();
        assert_eq!(s.policy.manager, crate::cost::Provider::Claude);
        assert_eq!(s.policy.reviewer, crate::cost::Provider::Codex, "la relecture ne suit pas le manager");
        run(&mut s, Actor::Human, POLICY_SET, json!({ "reviewer": "claude" })).unwrap();
        assert_eq!(s.policy.reviewer, crate::cost::Provider::Claude);
    }

    #[test]
    fn zyvro_can_close_any_decision_that_lost_its_object() {
        let mut s = ProjectState::default();
        let ask = json!({ "kind": "quota", "title": "Limite", "actions": [{ "id": "go/claude:seven_day:1", "label": "Continuer" }, { "id": "wait/claude:seven_day:1", "label": "Attendre" }] });
        run(&mut s, Actor::System, ASK_HUMAN, ask).unwrap();
        // Seul Atlas Editor peut la clore ainsi ; l'humain choisit parmi les réponses proposées.
        let close = json!({ "decision": "D-1", "answer": EXPIRED, "note": "La limite a été réinitialisée." });
        assert!(matches!(run(&mut s, Actor::Human, DECISION_RESOLVE, close.clone()), Err(ToolError::Invalid(_))));
        run(&mut s, Actor::System, DECISION_RESOLVE, close).unwrap();
        let r = s.decisions[&DecisionId(1)].resolution.clone().unwrap();
        assert_eq!((r.answer.as_str(), r.label.as_str(), r.by), (EXPIRED, "Close par Atlas Editor", Actor::System));
    }

    #[test]
    fn knowledge_stays_true_and_the_human_keeps_his_decisions() {
        let mut s = planned_state();
        let session = Actor::Agent("t-1".into());
        let fact = json!({ "kind": "fact", "title": "Dépôt sans build ni tests", "body": "Rien à construire.", "tags": [" Build ", "build", "Tests"] });
        run(&mut s, session.clone(), KNOWLEDGE_RECORD, fact).unwrap();
        let k1 = s.knowledge[0].clone();
        assert_eq!((k1.task, k1.tags.clone()), (Some(TaskId(1)), vec!["build".to_owned(), "tests".to_owned()]));

        // Même chose dite autrement : refusée, avec un renvoi vers l'existante.
        let again = json!({ "kind": "fact", "title": "Dépôt sans tests ni build", "body": "…" });
        let refused = run(&mut s, Actor::Agent("t-2".into()), KNOWLEDGE_RECORD, again).unwrap_err();
        assert!(refused.to_string().contains("K-1"), "{refused}");
        // Une décision ne s'invente pas.
        let decision = json!({ "kind": "decision", "title": "Choisir React", "body": "…" });
        assert!(matches!(run(&mut s, Actor::Manager, KNOWLEDGE_RECORD, decision), Err(ToolError::Forbidden(_))));

        // Corriger, puis retirer avec un remplaçant.
        assert!(matches!(run(&mut s, session.clone(), KNOWLEDGE_UPDATE, json!({ "id": "K-1", "note": "rien" })), Err(ToolError::Invalid(_))));
        run(&mut s, Actor::Agent("t-2".into()), KNOWLEDGE_UPDATE, json!({ "id": "K-1", "body": "Rien à construire ; npm test arrive.", "note": "précision" })).unwrap();
        assert_eq!((s.knowledge[0].revisions, s.knowledge[0].revised.as_ref().map(|r| r.2.as_str())), (1, Some("précision")));
        run(&mut s, session.clone(), KNOWLEDGE_RECORD, json!({ "kind": "fact", "title": "Tests lancés par npm test", "body": "node test.js" })).unwrap();
        run(&mut s, session.clone(), KNOWLEDGE_RETIRE, json!({ "id": "K-1", "reason": "le dépôt a des tests", "replaced_by": "K-2" })).unwrap();
        let search = run(&mut s, session.clone(), KNOWLEDGE_SEARCH, json!({ "query": "build tests du dépôt" })).unwrap();
        let ids: Vec<&str> = search["results"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["K-2"]);
        assert!(matches!(run(&mut s, session.clone(), KNOWLEDGE_UPDATE, json!({ "id": "K-1", "body": "x", "note": "y" })), Err(ToolError::Invalid(_))), "retirée");

        // Une réponse de l'humain devient une décision que lui seul change.
        run(&mut s, Actor::Manager, ASK_HUMAN, json!({ "kind": "question", "title": "Langue de la doc ?", "task": "T-1", "choices": [{ "key": "fr", "label": "Français" }, { "key": "en", "label": "Anglais" }] })).unwrap();
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "fr" })).unwrap();
        let k3 = s.knowledge.last().unwrap().clone();
        assert_eq!((k3.kind, k3.task), (KnowledgeKind::Decision, Some(TaskId(1))));
        let retire = json!({ "id": k3.id, "reason": "je ne suis pas d’accord" });
        assert!(matches!(run(&mut s, Actor::Manager, KNOWLEDGE_RETIRE, retire.clone()), Err(ToolError::Forbidden(_))));
        run(&mut s, Actor::Human, KNOWLEDGE_RETIRE, retire).unwrap();
    }

    #[test]
    fn the_project_map_stays_short_and_versioned() {
        let mut s = ProjectState::default();
        assert!(run(&mut s, Actor::Manager, PROJECT_MAP, json!({})).unwrap()["text"].is_null());
        let write = |text: &str| json!({ "text": text, "note": "première carte" });
        assert!(matches!(run(&mut s, Actor::System, PROJECT_MAP_UPDATE, write("x")), Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, Actor::Manager, PROJECT_MAP_UPDATE, write(&"é".repeat(MAP_MAX_CHARS + 1))), Err(ToolError::Invalid(_))));
        assert_eq!(run(&mut s, Actor::Manager, PROJECT_MAP_UPDATE, write("crates/ : le code")).unwrap()["version"], 1);
        assert!(matches!(run(&mut s, Actor::Agent("t-1".into()), PROJECT_MAP_UPDATE, write("crates/ : le code")), Err(ToolError::Invalid(_))), "inchangée");
        run(&mut s, Actor::Agent("t-1".into()), PROJECT_MAP_UPDATE, json!({ "text": "crates/ : le code\ndocs/ : la doc", "note": "ajout de docs/" })).unwrap();
        let read = run(&mut s, Actor::Manager, PROJECT_MAP, json!({})).unwrap();
        assert_eq!((read["version"].as_u64(), read["by"].as_str(), read["note"].as_str()), (Some(2), Some("t-1"), Some("ajout de docs/")));
    }

    #[test]
    fn finished_work_leaves_memory_but_not_the_project() {
        let mut s = planned_state();
        let day = 86_400_000;
        // T-1 fusionnée, avec une décision close ; T-2 attend encore T-1.
        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-1", "stage": "merged" })).unwrap();
        run(&mut s, Actor::System, ASK_HUMAN, json!({ "kind": "review", "title": "T-1", "task": "T-1", "actions": [{ "id": "approve/T-1", "label": "Oui" }] })).unwrap();
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "approve/T-1" })).unwrap();
        // Une question de quota répondue : elle doit tenir toute la fenêtre.
        run(&mut s, Actor::System, ASK_HUMAN, json!({ "kind": "quota", "title": "Limite", "actions": [{ "id": "go/claude:seven_day:1", "label": "Oui" }] })).unwrap();
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-2", "answer": "go/claude:seven_day:1" })).unwrap();
        let now = s.tasks[&TaskId(1)].updated_at;

        assert!(!s.archive(now + day), "trop récent");
        assert!(s.archive(now + 8 * day));
        assert!(!s.tasks.contains_key(&TaskId(1)) && s.tasks.contains_key(&TaskId(2)));
        assert!(!s.decisions.contains_key(&DecisionId(1)) && s.decisions.contains_key(&DecisionId(2)));
        assert_eq!((s.archived.tasks, s.archived.decisions), (1, 1));
        // L'intention garde une tâche vivante : elle reste.
        assert!(s.intents.contains_key(&IntentId(1)));

        // Archivée, T-1 compte toujours comme faite : T-2 n'est pas bloquée, et un
        // nouveau plan peut en dépendre ; une tâche qui n'a jamais existé, non.
        assert_eq!(s.effective_flag(&s.tasks[&TaskId(2)].clone()), None);
        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-2", "stage": "running" })).unwrap();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "suite" })).unwrap();
        let plan = |dep: &str| json!({ "intent": "I-2", "tasks": [{ "key": "a", "title": "A", "brief": "", "role": "implementer", "budget": 100000, "depends_on": [dep] }] });
        assert!(matches!(run(&mut s, Actor::Manager, PLAN_COMMIT, plan("T-99")), Err(ToolError::Invalid(_))));
        run(&mut s, Actor::Manager, PLAN_COMMIT, plan("T-1")).unwrap();
        // Les identifiants continuent après les archivés.
        assert!(s.tasks.contains_key(&TaskId(3)));

        assert!(s.archive(now + 50 * day), "la réponse de quota part après sa fenêtre");
        assert!(!s.decisions.contains_key(&DecisionId(2)));
    }

    #[test]
    fn a_session_leaves_the_map_right_before_its_review() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Tests" })).unwrap();
        let task = |key: &str, touches: &[&str]| json!({ "key": key, "title": key, "brief": "", "role": "implementer", "budget": 100000, "touches": touches });
        run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("vfs", &["crates/kage_vfs"]), task("doc", &["README.md"])] })).unwrap();
        run(&mut s, Actor::Human, PLAN_LAUNCH, json!({ "intent": "I-1" })).unwrap();
        let session = Actor::Agent("t-1".into());
        let review = |task: &str| json!({ "task": task, "stage": "review", "activity": "fait" });
        // Sans carte, rien n'est exigé (le manager l'écrira).
        run(&mut s, session.clone(), TASK_UPDATE, json!({ "task": "T-1", "stage": "running" })).unwrap();
        run(&mut s, Actor::Manager, PROJECT_MAP_UPDATE, json!({ "text": "Workspace : `crates/*` pour les crates moteur.\n`crates/kage_i18n` : localisation.", "note": "v1" })).unwrap();
        let refused = run(&mut s, session.clone(), TASK_UPDATE, review("T-1"));
        assert!(matches!(&refused, Err(ToolError::Invalid(m)) if m.contains("crates/kage_vfs")), "{refused:?}");
        // La session l'ajoute (par son nom, sans le chemin, ça suffit), puis passe.
        run(&mut s, session.clone(), PROJECT_MAP_UPDATE, json!({ "text": "Workspace : `crates/*` pour les crates moteur.\n`crates/kage_i18n` : localisation.\nkage_vfs : système de fichiers virtuel, tests/boundaries.rs.", "note": "kage_vfs" })).unwrap();
        run(&mut s, session.clone(), TASK_UPDATE, review("T-1")).unwrap();
        // Un fichier à la racine ne demande rien ; Atlas Editor et l'humain ne sont jamais retenus.
        run(&mut s, Actor::Agent("t-2".into()), TASK_UPDATE, json!({ "task": "T-2", "stage": "running" })).unwrap();
        run(&mut s, Actor::Agent("t-2".into()), TASK_UPDATE, review("T-2")).unwrap();
        let map = s.project_map.clone().unwrap();
        assert_eq!(map.unmapped(&["crates/kage_save/src/lib.rs".into(), "crates/kage_save".into(), "crates/kage_vfs/x.rs".into()]), vec!["crates/kage_save"]);
        // Une carte presque pleine n'exige plus rien.
        let full = ProjectMap { text: "x".repeat(MAP_MAX_CHARS - 10), ..map };
        assert!(!full.has_room() && full.unmapped(&["crates/a".into()]) == vec!["crates/a"]);
    }

    #[test]
    fn delivered_work_stays_in_the_project_history_after_archiving() {
        use crate::cost::{Provider, Run, RunOutcome, RunRole, Tokens};
        use crate::history;
        let mut s = planned_state();
        let day = 86_400_000;
        for (task, summary) in [("T-1", "File d’E/S asynchrone, 12 tests"), ("T-2", "Tests de charge : 3 bugs corrigés")] {
            run(&mut s, Actor::Agent(task.to_lowercase()), TASK_UPDATE, json!({ "task": task, "stage": "review", "activity": summary })).unwrap();
            run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": task, "stage": "merged" })).unwrap();
        }
        let spent = |role, task: Option<&str>, cents| Run {
            provider: Provider::Claude,
            role,
            agent: "a".into(),
            task: task.map(str::to_owned),
            intent: Some("I-1".into()),
            model: None,
            effort: None,
            started_at: 0,
            ended_at: 1,
            tokens: Tokens { input: 100, output: 50, ..Tokens::default() },
            cost_cents: Some(cents),
            turns: None,
            outcome: RunOutcome::Done,
        };
        for r in [spent(RunRole::Manager, None, 10), spent(RunRole::Session, Some("T-1"), 40), spent(RunRole::Session, Some("T-2"), 50)] {
            s.apply(&Event { seq: s.seq + 1, at: 2_000, actor: Actor::System, tool: None, kind: EventKind::RunRecorded { run: r } });
        }
        // Encore en cours : pas dans l'histoire.
        assert!(history::entries(&s).is_empty());
        run(&mut s, Actor::System, INTENT_UPDATE, json!({ "intent": "I-1", "status": "delivered" })).unwrap();
        let delivered_at = s.intents[&IntentId(1)].finished_at.expect("livrée à un moment");
        run(&mut s, Actor::System, INTENT_UPDATE, json!({ "intent": "I-1", "status": "done" })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].finished_at, Some(delivered_at), "validée garde le moment de la livraison");

        let live = history::entries(&s);
        assert_eq!(live.len(), 1);
        assert!(live[0].in_memory);
        assert_eq!((live[0].merged(), live[0].totals.cost_cents, live[0].totals.runs), (2, 100, 3), "le manager compte aussi");

        // Une semaine plus tard, tout quitte la mémoire… sauf son chapitre.
        let later = s.tasks.values().map(|t| t.updated_at).max().unwrap() + 8 * day;
        assert!(s.archive(later));
        assert!(s.intents.is_empty() && s.tasks.is_empty() && s.costs.intents.is_empty());
        let kept = history::entries(&s);
        assert_eq!(kept.len(), 1);
        let e = &kept[0];
        assert!(!e.in_memory);
        assert_eq!((e.title.as_str(), e.status, e.finished_at), ("Streaming de textures", IntentStatus::Done, delivered_at));
        assert_eq!(e.tasks.iter().map(|t| t.id).collect::<Vec<_>>(), vec![TaskId(1), TaskId(2)]);
        assert_eq!(e.tasks[1].summary.as_deref(), Some("Tests de charge : 3 bugs corrigés"));
        assert_eq!((e.totals.cost_cents, e.totals.runs), (100, 3));
        assert!(!e.reverted());
        // Cherchée comme un humain la cherche : sans accents, n'importe quel mot.
        assert!(e.matches("charge corriges") && e.matches("t-2") && e.matches("STREAMING") && !e.matches("audio"));
        let o = history::overview(&s, &kept);
        assert_eq!((o.delivered, o.dropped, o.merged_tasks, o.forgotten), (1, 0, 2, 0));
    }

    #[test]
    fn only_the_human_chooses_the_checks_and_zyvro_owns_their_gates() {
        let mut s = planned_state();
        let session = Actor::Agent("t-1".into());
        let checks = json!({ "build": "cargo build", "tests": " cargo test ", "format": "" });
        assert!(matches!(run(&mut s, Actor::Manager, CHECKS_SET, checks.clone()), Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, session.clone(), CHECKS_SET, checks.clone()), Err(ToolError::Forbidden(_))));
        // Avant : la session déclare ses tests elle-même.
        run(&mut s, session.clone(), TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "tests", "state": "passed" }] })).unwrap();

        run(&mut s, Actor::Human, CHECKS_SET, checks).unwrap();
        let set = s.checks.clone().unwrap();
        assert_eq!((set.tests.as_deref(), set.format), (Some("cargo test"), None));
        // Après : Atlas Editor les tient ; le format, non configuré, reste à la session.
        let tests = json!({ "task": "T-1", "gates": [{ "gate": "tests", "state": "passed" }] });
        assert!(matches!(run(&mut s, session.clone(), TASK_UPDATE, tests.clone()), Err(ToolError::Forbidden(_))));
        run(&mut s, session, TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "format", "state": "passed" }] })).unwrap();
        run(&mut s, Actor::System, TASK_UPDATE, tests).unwrap();
    }

    #[test]
    fn a_second_agent_reviews_and_never_the_author() {
        let mut s = planned_state();
        let session = Actor::Agent("t-1".into());
        let reviewer = Actor::Agent("relecture-t-1".into());
        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-1", "stage": "review", "agent": "t-1", "activity": "Fait et vérifié." })).unwrap();
        let verdict = json!({ "task": "T-1", "verdict": "approve", "summary": "Le brief est rempli." });

        // Pas de relecture sans demande d'Atlas Editor.
        assert!(matches!(run(&mut s, reviewer.clone(), REVIEW_SUBMIT, verdict.clone()), Err(ToolError::Invalid(_))));
        // La session ne valide pas sa revue elle-même.
        let self_pass = json!({ "task": "T-1", "gates": [{ "gate": "review", "state": "passed" }] });
        assert!(matches!(run(&mut s, session.clone(), TASK_UPDATE, self_pass), Err(ToolError::Forbidden(_))));

        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-1", "gates": [{ "gate": "review", "state": "running" }] })).unwrap();
        assert!(matches!(run(&mut s, session, REVIEW_SUBMIT, verdict.clone()), Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, Actor::Human, REVIEW_SUBMIT, verdict), Err(ToolError::Forbidden(_))));
        let vague = json!({ "task": "T-1", "verdict": "changes", "summary": "Bof." });
        assert!(matches!(run(&mut s, reviewer.clone(), REVIEW_SUBMIT, vague), Err(ToolError::Invalid(_))));

        let changes = json!({
            "task": "T-1", "verdict": "changes", "summary": "Une ligne en trop.",
            "findings": [{ "file": "NOTES.md", "line": 2, "severity": "blocking", "text": "Retirer la deuxième ligne." }]
        });
        run(&mut s, reviewer.clone(), REVIEW_SUBMIT, changes.clone()).unwrap();
        let task = &s.tasks[&TaskId(1)];
        assert_eq!(task.gates.get(GateKind::Review), GateState::Failed);
        assert_eq!(s.reviews[&TaskId(1)][0].findings[0].line, Some(2));
        assert_eq!(task.activity.as_deref(), Some("Fait et vérifié."), "le compte rendu de la session reste");
        // Une relecture par demande.
        assert!(matches!(run(&mut s, reviewer, REVIEW_SUBMIT, changes), Err(ToolError::Invalid(_))));
    }

    #[test]
    fn catalog_schemas_are_objects() {
        for tool in catalog() {
            let schema = tool.input_schema();
            assert_eq!(schema.get("type"), Some(&json!("object")), "{}", tool.name);
        }
    }

    #[test]
    fn plan_assigns_ids_and_blocks_dependents() {
        let s = planned_state();
        assert_eq!(s.intents[&IntentId(1)].status, IntentStatus::Planned);
        assert!(s.tasks.values().all(|t| t.stage == Stage::Ready));
        let queue = &s.tasks[&TaskId(1)];
        let tests = &s.tasks[&TaskId(2)];
        assert_eq!(tests.depends_on, vec![TaskId(1)]);
        assert_eq!(s.effective_flag(queue), None);
        assert_eq!(s.effective_flag(tests), Some(Flag::Blocked));
        assert_eq!(tests.budget_label(), "0 $ / 4 $");
    }

    #[test]
    fn the_manager_picks_model_and_effort_the_human_can_change_them() {
        use crate::models::{Effort, ModelTier};
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        let tasks = json!([
            { "key": "doc", "title": "Doc", "brief": "…", "role": "implementer", "budget": 150000, "model": "haiku", "effort": "low", "choice_why": "  mécanique  " },
            { "key": "race", "title": "Course", "brief": "…", "role": "implementer", "budget": 600000, "model": "opus", "effort": "xhigh" },
            { "key": "plain", "title": "Rien", "brief": "…", "role": "implementer", "budget": 150000 }
        ]);
        run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": tasks })).unwrap();
        let doc = &s.tasks[&TaskId(1)];
        assert_eq!((doc.model, doc.effort, doc.choice_why.as_deref()), (Some(ModelTier::Haiku), Some(Effort::Low), Some("mécanique")));
        assert_eq!(crate::models::for_session(&s, &s.tasks[&TaskId(3)]).short(), "Sonnet · élevé", "sans choix : le défaut");
        // Une session ne choisit pas son propre modèle.
        assert!(run(&mut s, Actor::Agent("t-2".into()), TASK_UPDATE, json!({ "task": "T-2", "model": "fable" })).is_err());
        run(&mut s, Actor::Human, TASK_UPDATE, json!({ "task": "T-2", "model": "sonnet" })).unwrap();
        let race = &s.tasks[&TaskId(2)];
        assert_eq!((race.model, race.effort, race.choice_why.as_deref()), (Some(ModelTier::Sonnet), Some(Effort::Xhigh), Some("choisi par l’humain")));
        // Plafond des réglages.
        run(&mut s, Actor::Human, POLICY_SET, json!({ "max_effort": "high" })).unwrap();
        let choice = crate::models::for_session(&s, &s.tasks[&TaskId(2)]);
        assert_eq!((choice.effort, choice.capped), (Effort::High, true));
    }

    #[test]
    fn only_the_manager_commits_plans() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        let err = run(&mut s, Actor::Human, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [] })).unwrap_err();
        assert!(matches!(err, ToolError::Forbidden(_)));
    }

    #[test]
    fn plan_rejects_cycles_and_unknown_dependencies() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        let task = |key: &str, dep: &str| json!({ "key": key, "title": key, "brief": "", "role": "explorer", "budget": 100000, "depends_on": [dep] });
        let cycle = run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a", "b"), task("b", "a")] }));
        assert!(matches!(cycle, Err(ToolError::Invalid(m)) if m.contains("cycle")));
        let unknown = run(&mut s, Actor::Manager, PLAN_COMMIT, json!({ "intent": "I-1", "tasks": [task("a", "zzz")] }));
        assert!(matches!(unknown, Err(ToolError::Invalid(_))));
        assert!(s.tasks.is_empty());
    }

    #[test]
    fn a_task_cannot_start_before_its_dependencies() {
        let mut s = planned_state();
        let err = run(&mut s, Actor::Agent("load-tester".into()), TASK_UPDATE, json!({ "task": "T-2", "stage": "running" })).unwrap_err();
        assert!(matches!(err, ToolError::Invalid(m) if m.contains("T-1")));
        // Approuvée ne suffit pas : sa fusion peut encore échouer.
        run(&mut s, Actor::Agent("streamer".into()), TASK_UPDATE, json!({ "task": "T-1", "stage": "approved" })).unwrap();
        assert!(run(&mut s, Actor::Agent("load-tester".into()), TASK_UPDATE, json!({ "task": "T-2", "stage": "running" })).is_err());
        run(&mut s, Actor::System, TASK_UPDATE, json!({ "task": "T-1", "stage": "merged" })).unwrap();
        run(&mut s, Actor::Agent("load-tester".into()), TASK_UPDATE, json!({ "task": "T-2", "stage": "running", "spent_add": 120 })).unwrap();
        let t2 = &s.tasks[&TaskId(2)];
        assert_eq!(t2.stage, Stage::Running);
        assert_eq!(t2.agent.as_deref(), Some("load-tester"));
        assert_eq!(t2.budget_label(), "1,20 $ / 4 $");
        assert_eq!(s.active_agents(), 1);
    }

    #[test]
    fn human_answer_to_a_question_becomes_knowledge() {
        let mut s = planned_state();
        let out = run(
            &mut s,
            Actor::Manager,
            ASK_HUMAN,
            json!({
                "kind": "question",
                "title": "Quel filtre pour réduire les mips ?",
                "task": "T-1",
                "choices": [
                    { "key": "1", "label": "Kaiser", "text": "Le plus net.", "recommended": true },
                    { "key": "2", "label": "Box", "text": "4 fois plus rapide." }
                ]
            }),
        )
        .unwrap();
        assert_eq!(out["decision"], json!("D-1"));
        assert_eq!(s.waiting_count(), 1);
        assert_eq!(s.effective_flag(&s.tasks[&TaskId(1)]), Some(Flag::Waiting));

        // Le manager ne tranche pas une question.
        let err = run(&mut s, Actor::Manager, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "1" })).unwrap_err();
        assert!(matches!(err, ToolError::Forbidden(_)));
        // Une réponse hors liste est refusée.
        assert!(run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "9" })).is_err());

        let out = run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "1", "note": "garder la netteté" })).unwrap();
        assert_eq!(out["knowledge"], json!("K-1"));
        assert_eq!(s.waiting_count(), 0);
        let k = &s.knowledge[0];
        assert!(k.body.contains("Kaiser") && k.body.contains("garder la netteté"));

        let found = run(&mut s, Actor::Agent("mip".into()), KNOWLEDGE_SEARCH, json!({ "query": "filtre MIPS" })).unwrap();
        assert_eq!(found["results"][0]["id"], json!("K-1"));
    }

    #[test]
    fn permissions_get_default_actions_and_the_manager_may_decide_them() {
        let mut s = planned_state();
        run(&mut s, Actor::Agent("streamer".into()), ASK_HUMAN, json!({ "kind": "perm_shell", "title": "Recompiler job_system", "command": "cmake --build build" })).unwrap();
        let d = &s.decisions[&DecisionId(1)];
        assert_eq!(d.actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["once", "session", "always", "deny"]);
        run(&mut s, Actor::Manager, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "once" })).unwrap();
        assert!(s.knowledge.is_empty());
        assert!(s.journal.iter().any(|j| j.tool.as_deref() == Some(DECISION_RESOLVE)));
    }

    #[test]
    fn a_token_budget_written_in_thousands_is_rejected() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "x" })).unwrap();
        let err = run(
            &mut s,
            Actor::Manager,
            PLAN_COMMIT,
            json!({ "intent": "I-1", "tasks": [{ "key": "a", "title": "a", "brief": "", "role": "implementer", "budget": 800 }] }),
        )
        .unwrap_err();
        assert!(matches!(err, ToolError::Invalid(m) if m.contains("400000")));
    }

    #[test]
    fn permission_requests_become_readable_decisions() {
        let bash: PermissionRequest = serde_json::from_value(json!({
            "tool_name": "Bash",
            "input": { "command": "git commit -m \"Ajoute HELLO.md\"", "description": "Committer le travail" }
        }))
        .unwrap();
        let ask = bash.ask(Some(TaskId(3)));
        assert_eq!(ask["kind"], json!("perm_shell"));
        assert_eq!(ask["title"], json!("Lancer « git commit -m \"Ajoute HELLO.md\" »"));
        assert_eq!(ask["task"], json!("T-3"));
        assert_eq!(bash.reply("once", None)["behavior"], json!("allow"));
        assert_eq!(bash.reply("once", None)["updatedInput"]["command"], bash.input["command"]);
        let deny = bash.reply("deny", Some("pas sur main"));
        assert_eq!(deny["behavior"], json!("deny"));
        assert!(deny["message"].as_str().unwrap().contains("pas sur main"));

        let cd: PermissionRequest = serde_json::from_value(json!({
            "tool_name": "Bash",
            "input": { "command": "cd \"C:/x/worktrees/T-2\" && git --version > VERSIONS.md" }
        }))
        .unwrap();
        assert_eq!(cd.ask(None)["title"], json!("Lancer « git --version > VERSIONS.md »"));

        let edit: PermissionRequest =
            serde_json::from_value(json!({ "tool_name": "Write", "input": { "file_path": "C:/x/HELLO.md" } })).unwrap();
        assert_eq!(edit.kind(), DecisionKind::PermEdit);
        assert_eq!(edit.ask(None)["title"], json!("Modifier C:/x/HELLO.md"));

        // La demande se pose avec les outils ordinaires.
        let mut s = planned_state();
        run(&mut s, Actor::Agent("t-1".into()), ASK_HUMAN, bash.ask(Some(TaskId(1)))).unwrap();
        assert_eq!(s.decisions[&DecisionId(1)].command.as_deref(), Some("git commit -m \"Ajoute HELLO.md\""));
    }

    #[test]
    fn questions_need_two_answers() {
        let mut s = planned_state();
        let err = run(&mut s, Actor::Manager, ASK_HUMAN, json!({ "kind": "question", "title": "Et alors ?" })).unwrap_err();
        assert!(matches!(err, ToolError::Invalid(_)));
    }

    #[test]
    fn events_round_trip_through_json() {
        let mut s = ProjectState::default();
        let outcome = execute(&s, &Actor::Human, INTENT_SUBMIT, json!({ "text": "Bonjour" }), 5).unwrap();
        let event = Event { seq: 1, at: 5, actor: Actor::Human, tool: Some(INTENT_SUBMIT.into()), kind: outcome.events.into_iter().next().unwrap() };
        let line = serde_json::to_string(&event).unwrap();
        let back: Event = serde_json::from_str(&line).unwrap();
        assert_eq!(back, event);
        s.apply(&back);
        assert_eq!(s.intents[&IntentId(1)].text, "Bonjour");
    }

    #[test]
    fn unknown_tools_and_bad_arguments_are_reported() {
        let s = ProjectState::default();
        assert!(matches!(execute(&s, &Actor::Human, "nope", Value::Null, 0), Err(ToolError::UnknownTool(_))));
        assert!(matches!(execute(&s, &Actor::Human, INTENT_SUBMIT, json!({ "txt": 1 }), 0), Err(ToolError::BadArguments(_))));
    }

    fn order(s: &ProjectState) -> Vec<String> {
        s.roadmap.iter().map(|m| format!("{}:{}", m.id, m.horizon.label())).collect()
    }

    /// Un jalon complet : objectif, critères de sortie.
    fn jalon(title: &str, horizon: &str) -> Value {
        json!({ "title": title, "goal": format!("{title} utilisable"), "criteria": ["Les tests passent", "La doc l’explique"], "horizon": horizon })
    }

    #[test]
    fn the_roadmap_belongs_to_the_human_and_the_manager_proposes() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("VFS de production", "now")).unwrap();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("Sauvegardes cloud", "next")).unwrap();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("Paquet Windows", "now")).unwrap();
        assert_eq!(order(&s), vec!["R-1:Maintenant", "R-3:Maintenant", "R-2:Ensuite"]);
        assert_eq!(s.roadmap[0].status, MilestoneStatus::Active);
        assert_eq!(s.roadmap[0].criteria.len(), 2);

        // Un jalon sans critère de sortie n'en est pas un ; les sessions et Atlas Editor n'en ajoutent pas.
        let bare = json!({ "title": "Portage Linux", "goal": "Linux", "horizon": "later" });
        assert!(matches!(run(&mut s, Actor::Human, ROADMAP_ADD, bare), Err(ToolError::Invalid(_))));
        let session = Actor::Agent("t-1".into());
        assert!(matches!(run(&mut s, session.clone(), ROADMAP_ADD, jalon("Portage Linux", "later")), Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, Actor::System, ROADMAP_ADD, jalon("Portage Linux", "later")), Err(ToolError::Forbidden(_))));
        assert!(matches!(run(&mut s, Actor::Human, ROADMAP_ADD, jalon("VFS production", "later")), Err(ToolError::Invalid(_))));

        // Le manager propose ; il réécrit sa proposition, pas les jalons de l'humain.
        run(&mut s, Actor::Manager, ROADMAP_ADD, jalon("Portage Linux", "later")).unwrap();
        assert_eq!(s.roadmap[3].status, MilestoneStatus::Proposed);
        run(&mut s, Actor::Manager, ROADMAP_UPDATE, json!({ "milestone": "R-4", "title": "Portage Linux et macOS" })).unwrap();
        let rewrite = json!({ "milestone": "R-1", "criteria": ["Autre chose"] });
        assert!(matches!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, rewrite), Err(ToolError::Forbidden(_))));
        let mv = json!({ "milestone": "R-1", "horizon": "later" });
        assert!(matches!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, mv), Err(ToolError::Forbidden(_))));
        let keep = json!({ "milestone": "R-4", "status": "active" });
        assert!(matches!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, keep.clone()), Err(ToolError::Forbidden(_))));
        run(&mut s, Actor::Human, ROADMAP_UPDATE, keep).unwrap();

        // Au bilan, il constate les critères ; il ne dit pas le jalon atteint : la validation le fait.
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Monte les archives", "milestone": "R-1" })).unwrap();
        let checks = json!({ "milestone": "R-1", "intent": "I-1", "checks": [{ "criterion": 1, "met": true, "evidence": "npm test : 12 ok" }, { "criterion": 2, "met": false, "evidence": "README muet" }] });
        run(&mut s, Actor::Manager, ROADMAP_UPDATE, checks).unwrap();
        let r1 = s.milestone(MilestoneId(1)).unwrap();
        assert_eq!((r1.criteria[0].met, r1.criteria[1].met, r1.criteria_left().len()), (true, false, 1));
        assert!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, json!({ "milestone": "R-1", "checks": [{ "criterion": 3, "met": true }] })).is_err());
        let reached = json!({ "milestone": "R-1", "status": "reached", "reason": "fini" });
        assert!(matches!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, reached.clone()), Err(ToolError::Forbidden(_))));
        // Atlas Editor, lui, ne fait que le dire atteint (à la validation d'une livraison).
        assert!(run(&mut s, Actor::System, ROADMAP_UPDATE, json!({ "milestone": "R-1", "title": "x" })).is_err());
        run(&mut s, Actor::System, ROADMAP_UPDATE, reached).unwrap();
        assert_eq!(s.milestone(MilestoneId(1)).unwrap().status, MilestoneStatus::Reached);
        // Rouvrir revient à l'humain.
        let reopen = json!({ "milestone": "R-1", "status": "active" });
        assert!(run(&mut s, Actor::Manager, ROADMAP_UPDATE, reopen.clone()).is_err());
        run(&mut s, Actor::Human, ROADMAP_UPDATE, reopen).unwrap();
        assert!(s.milestone(MilestoneId(1)).unwrap().closed.is_none());

        // Réécrire les critères garde l'état de ceux qui n'ont pas changé.
        run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "criteria": ["Les tests passent", "Un exemple tourne"] })).unwrap();
        let r1 = s.milestone(MilestoneId(1)).unwrap();
        assert_eq!((r1.criteria[0].met, r1.criteria[1].met), (true, false));

        let read = run(&mut s, session, ROADMAP, json!({})).unwrap();
        assert_eq!(read["now"][0]["intents"][0]["id"], "I-1");
        assert_eq!(read["now"][0]["criteria"][0]["met"], true);
        assert_eq!(read["later"][0]["title"], "Portage Linux et macOS");
    }

    #[test]
    fn a_milestone_waits_for_those_it_depends_on() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("Événements", "now")).unwrap();
        let mut tasks = jalon("Système de tâches", "now");
        tasks["depends_on"] = json!(["R-1"]);
        run(&mut s, Actor::Human, ROADMAP_ADD, tasks).unwrap();
        assert_eq!(s.milestone(MilestoneId(2)).unwrap().depends_on, vec![MilestoneId(1)]);
        // Pas de cycle, pas d'inconnu.
        assert!(run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "depends_on": ["R-2"] })).is_err());
        assert!(run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "depends_on": ["R-9"] })).is_err());
        // Ni lancé avant R-1, ni par Atlas Editor.
        let launch = json!({ "text": "Système de tâches", "milestone": "R-2" });
        assert!(matches!(run(&mut s, Actor::Human, INTENT_SUBMIT, launch.clone()), Err(ToolError::Invalid(_))));
        assert_eq!(s.milestone_phase(s.milestone(MilestoneId(2)).unwrap()), crate::roadmap::Phase::Blocked(MilestoneId(1)));
        run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "status": "reached" })).unwrap();
        run(&mut s, Actor::Human, INTENT_SUBMIT, launch).unwrap();
    }

    #[test]
    fn roadmap_items_move_between_horizons() {
        let mut s = ProjectState::default();
        for (title, h) in [("Un", "now"), ("Deux", "now"), ("Trois", "next")] {
            run(&mut s, Actor::Human, ROADMAP_ADD, jalon(&format!("Jalon {title}"), h)).unwrap();
        }
        run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-2", "after": "" })).unwrap();
        assert_eq!(order(&s), vec!["R-2:Maintenant", "R-1:Maintenant", "R-3:Ensuite"]);
        run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-2", "horizon": "next" })).unwrap();
        assert_eq!(order(&s), vec!["R-1:Maintenant", "R-3:Ensuite", "R-2:Ensuite"]);
        let wrong = json!({ "milestone": "R-2", "after": "R-1" });
        assert!(matches!(run(&mut s, Actor::Human, ROADMAP_UPDATE, wrong), Err(ToolError::Invalid(_))));
        let mut four = jalon("Jalon Quatre", "next");
        four["after"] = json!("R-3");
        run(&mut s, Actor::Human, ROADMAP_ADD, four).unwrap();
        assert_eq!(order(&s), vec!["R-1:Maintenant", "R-3:Ensuite", "R-4:Ensuite", "R-2:Ensuite"]);
    }

    #[test]
    fn intents_link_to_one_milestone_at_a_time() {
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("VFS de production", "now")).unwrap();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("Sauvegardes cloud", "next")).unwrap();
        run(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Monte les archives" })).unwrap();
        assert!(run(&mut s, Actor::System, INTENT_SUBMIT, json!({ "text": "Seul" })).is_err(), "Atlas Editor n’ouvre une intention que pour la feuille de route");
        run(&mut s, Actor::System, INTENT_SUBMIT, json!({ "text": crate::roadmap::proposal_request(true) })).unwrap();
        run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-2", "status": "dropped" })).unwrap();
        run(&mut s, Actor::Manager, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-1" })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].milestone, Some(MilestoneId(1)));
        run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-2" })).unwrap();
        assert!(s.milestone(MilestoneId(1)).unwrap().intents.is_empty());
        assert_eq!(s.milestone(MilestoneId(2)).unwrap().intents, vec![IntentId(1)]);
        assert!(run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-2" })).is_err(), "déjà rattachée");
        run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "" })).unwrap();
        assert_eq!(s.intents[&IntentId(1)].milestone, None);
        run(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-2", "status": "dropped", "reason": "Abandonné" })).unwrap();
        assert!(run(&mut s, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-2" })).is_err());
        let session = Actor::Agent("t-1".into());
        assert!(matches!(run(&mut s, session, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-1" })), Err(ToolError::Forbidden(_))));
        run(&mut s, Actor::System, INTENT_SUBMIT, json!({ "text": "VFS de production", "milestone": "R-1" })).unwrap();
        assert_eq!(s.milestone(MilestoneId(1)).unwrap().intents, vec![IntentId(3)]);
    }

    #[test]
    fn continuing_a_milestone_wakes_the_manager() {
        let mut s = planned_state();
        let ask = json!({ "kind": "delivery", "title": "Livrée", "intent": "I-1",
            "actions": [{ "id": "continue/I-1", "label": "Continuer le jalon" }, { "id": "accept/I-1", "label": "Valider quand même" }] });
        run(&mut s, Actor::System, ASK_HUMAN, ask).unwrap();
        let before = s.intents[&IntentId(1)].messages.len();
        s.apply(&Event { seq: s.seq + 1, at: 9, actor: Actor::System, tool: None, kind: EventKind::IntentRead { intent: IntentId(1), upto: before } });
        assert!(!s.intents[&IntentId(1)].awaits_manager());
        run(&mut s, Actor::Human, DECISION_RESOLVE, json!({ "decision": "D-1", "answer": "continue/I-1" })).unwrap();
        assert!(s.intents[&IntentId(1)].awaits_manager(), "le manager reprend le jalon");
    }

    #[test]
    fn the_roadmap_survives_the_journal() {
        let mut s = ProjectState::default();
        let mut events = Vec::new();
        let mut step = |s: &mut ProjectState, actor: Actor, tool: &str, input: Value| {
            let at = 10 + s.seq;
            for kind in execute(s, &actor, tool, input, at).unwrap().events {
                let event = Event { seq: s.seq + 1, at, actor: actor.clone(), tool: Some(tool.into()), kind };
                let back: Event = serde_json::from_str(&serde_json::to_string(&event).unwrap()).unwrap();
                assert_eq!(back, event);
                s.apply(&back);
                events.push(back);
            }
        };
        step(&mut s, Actor::Human, ROADMAP_ADD, jalon("VFS de production", "now"));
        step(&mut s, Actor::Human, INTENT_SUBMIT, json!({ "text": "Monte les archives", "milestone": "R-1" }));
        step(&mut s, Actor::Manager, ROADMAP_UPDATE, json!({ "milestone": "R-1", "intent": "I-1", "checks": [{ "criterion": 1, "met": true, "evidence": "ok" }] }));
        step(&mut s, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "scope": "Lecture seule", "status": "reached" }));
        let mut replayed = ProjectState::default();
        for e in &events {
            replayed.apply(e);
        }
        assert_eq!(replayed.roadmap, s.roadmap);
        assert_eq!(replayed.next_milestone_id(), MilestoneId(2));
        let old: Intent = serde_json::from_str(r#"{"id":"I-1","text":"x","author":"human","status":"open","created_at":1}"#).unwrap();
        assert_eq!(old.milestone, None);
    }

    #[test]
    fn a_milestone_says_where_it_stands() {
        use crate::roadmap::Phase;
        let mut s = ProjectState::default();
        run(&mut s, Actor::Human, ROADMAP_ADD, jalon("Streaming de textures", "now")).unwrap();
        let phase = |s: &ProjectState| s.milestone_phase(s.milestone(MilestoneId(1)).unwrap());
        let tally = |s: &ProjectState| s.milestone_tally(s.milestone(MilestoneId(1)).unwrap());
        assert_eq!(phase(&s), Phase::NotStarted);
        let mut p = planned_state();
        p.roadmap = s.roadmap.clone();
        run(&mut p, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "milestone": "R-1" })).unwrap();
        assert_eq!((phase(&p), tally(&p)), (Phase::Running(IntentId(1)), (0, 2)));
        run(&mut p, Actor::System, TASK_UPDATE, json!({ "task": "T-1", "stage": "merged" })).unwrap();
        assert_eq!(tally(&p), (1, 2));
        run(&mut p, Actor::System, INTENT_UPDATE, json!({ "intent": "I-1", "status": "delivered" })).unwrap();
        assert_eq!(phase(&p), Phase::Delivered(IntentId(1)));
        run(&mut p, Actor::Human, INTENT_UPDATE, json!({ "intent": "I-1", "status": "done" })).unwrap();
        assert_eq!(phase(&p), Phase::Resume, "ses intentions sont closes, le jalon n’est pas atteint");
        run(&mut p, Actor::Human, ROADMAP_UPDATE, json!({ "milestone": "R-1", "status": "reached" })).unwrap();
        assert_eq!(phase(&p), Phase::Reached);
    }
}
