//! Le travail : une intention, découpée en tâches par l'agent chef.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::ids::{IntentId, MilestoneId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    /// Attend la réponse du manager : discussion, puis plan.
    Open,
    /// Un plan est proposé : l'humain le lance ou en discute.
    Proposed,
    /// Lancée : les sessions y travaillent.
    Planned,
    /// Tout est fusionné : l'humain valide le résultat ou demande une suite.
    Delivered,
    Done,
    Dropped,
}

/// Un message du fil d'une intention : l'humain et le manager y discutent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub from: Actor,
    pub text: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    pub id: IntentId,
    pub text: String,
    pub author: Actor,
    pub status: IntentStatus,
    pub created_at: u64,
    #[serde(default)]
    pub tasks: Vec<TaskId>,
    /// Le fil : le premier message est l'intention elle-même.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// Messages du fil déjà remis au manager.
    #[serde(default)]
    pub manager_read: usize,
    /// Quand elle a été livrée, ou abandonnée : sa place dans l'histoire du projet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// Son nom court, donné par l'humain ou par le manager. Sans nom, le titre
    /// se tire du texte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Qui l'a nommée : le manager ne remplace jamais un nom donné par l'humain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_by: Option<Actor>,
    /// L'étape de la feuille de route qu'elle fait avancer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneId>,
    /// Son plafond de consommation ; les intentions d'avant les budgets n'en ont pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<crate::budget::IntentBudget>,
}

/// Longueur d'un titre d'intention, au plus.
pub const NAME_MAX_CHARS: usize = 60;
/// Une phrase plus courte ne fait pas un titre : on la garde avec la suite.
const TITLE_MIN_WORDS: usize = 3;

impl Intent {
    /// Une intention minimale, pour les tests.
    #[doc(hidden)]
    pub fn new_for_tests(id: IntentId) -> Self {
        Intent {
            id,
            text: "test".into(),
            author: Actor::Human,
            status: IntentStatus::Planned,
            created_at: 0,
            tasks: Vec::new(),
            messages: Vec::new(),
            manager_read: 0,
            finished_at: None,
            name: None,
            named_by: None,
            milestone: None,
            budget: None,
        }
    }

    /// L'humain a écrit dans le fil depuis la dernière lecture du manager ; ou
    /// Atlas Editor vient de l'ouvrir pour une étape de la feuille de route.
    pub fn awaits_manager(&self) -> bool {
        self.status != IntentStatus::Dropped && self.messages.iter().enumerate().skip(self.manager_read).any(|(i, m)| Self::asks(i, m))
    }

    /// Un message auquel le manager répond : de l'humain, ou la demande qui
    /// ouvre l'intention, quel qu'en soit l'auteur.
    pub fn asks(index: usize, message: &Message) -> bool {
        message.from == Actor::Human || index == 0
    }

    /// Un titre court pour les listes : son nom, sinon la première phrase de
    /// l'intention.
    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| title_from_text(&self.text))
    }

    /// `actor` peut (re)nommer l'intention : l'humain toujours, le manager
    /// tant que l'humain ne l'a pas nommée lui-même.
    pub fn may_rename(&self, actor: &Actor) -> bool {
        match actor {
            Actor::Human => true,
            Actor::Manager => self.named_by != Some(Actor::Human),
            _ => false,
        }
    }

    /// Le manager a lu le fil, mais son tour s'est arrêté avant sa réponse
    /// (Atlas Editor fermé pendant qu'il réfléchissait) : ce que tu as écrit
    /// depuis sa dernière réponse reste sans réponse.
    pub fn turn_cut_short(&self) -> bool {
        let from = self.after_last_reply();
        matches!(self.status, IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned | IntentStatus::Delivered)
            && self.manager_read >= self.messages.len()
            && from < self.messages.len()
            && self.messages.iter().enumerate().skip(from).any(|(i, m)| Self::asks(i, m))
    }

    /// Où reprend le fil après la dernière réponse du manager.
    pub fn after_last_reply(&self) -> usize {
        self.messages.iter().rposition(|m| m.from == Actor::Manager).map_or(0, |i| i + 1)
    }
}

/// Un nom d'intention tel qu'on le donne, ramené à une forme propre : espaces
/// normalisés, sans guillemets ni point final, 60 caractères au plus. `None`
/// s'il ne reste rien.
pub fn clean_name(raw: &str) -> Option<String> {
    let name = squash(raw);
    let name = name.trim_matches(|c: char| matches!(c, '«' | '»' | '"' | '\'' | '“' | '”' | ' '));
    let name = trim_end_punct(name);
    if name.is_empty() { None } else { Some(clip_words(name, NAME_MAX_CHARS)) }
}

/// Le titre d'une intention sans nom : la première phrase de sa première
/// ligne (ou, si elle est trop longue, sa première proposition), avec une
/// capitale, coupée au mot.
pub fn title_from_text(text: &str) -> String {
    let line = squash(text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""));
    let mut title = first_sentence(&line);
    if title.chars().count() > NAME_MAX_CHARS {
        title = first_clause(title);
    }
    let title = capitalize(trim_end_punct(title));
    if title.is_empty() { "Sans titre".to_owned() } else { clip_words(&title, NAME_MAX_CHARS) }
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

fn trim_end_punct(s: &str) -> &str {
    s.trim_end_matches(['.', ',', ';', ':', '…', '-', '–', '—', '(', ' '])
}

/// Jusqu'à la première fin de phrase (« . », « ? », « ! », « : » suivis d'un
/// espace) qui laisse au moins trois mots ; la ligne entière sinon.
fn first_sentence(line: &str) -> &str {
    for (i, c) in line.char_indices() {
        if !matches!(c, '.' | '?' | '!' | ':' | '…') {
            continue;
        }
        let after = i + c.len_utf8();
        if !(line[after..].is_empty() || line[after..].starts_with(' ')) {
            continue;
        }
        let cut = &line[..if matches!(c, '?' | '!') { after } else { i }];
        if word_count(cut) >= TITLE_MIN_WORDS {
            return cut;
        }
    }
    line
}

/// Jusqu'à la première virgule (ou point-virgule, parenthèse, tiret long)
/// qui laisse au moins trois mots.
fn first_clause(s: &str) -> &str {
    for (i, c) in s.char_indices() {
        if matches!(c, ',' | ';' | '(' | '—' | '–') {
            let cut = s[..i].trim_end();
            if word_count(cut) >= TITLE_MIN_WORDS {
                return cut;
            }
        }
    }
    s
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Coupé au mot, « … » compris, sans finir sur un petit mot (« le », « de »).
fn clip_words(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    const SMALL: [&str; 22] = [
        "le", "la", "les", "l'", "de", "des", "du", "d'", "un", "une", "et", "ou", "à", "au", "aux", "en", "sur", "pour", "par", "avec", "the", "of",
    ];
    let mut words: Vec<&str> = Vec::new();
    let mut len = 0;
    for word in s.split(' ') {
        let next = len + usize::from(!words.is_empty()) + word.chars().count();
        if next > max - 1 {
            break;
        }
        len = next;
        words.push(word);
    }
    while words.len() > 1 && words.last().is_some_and(|w| SMALL.contains(&w.to_lowercase().as_str())) {
        words.pop();
    }
    let kept = if words.is_empty() { s.chars().take(max - 1).collect() } else { words.join(" ") };
    format!("{}…", trim_end_punct(&kept))
}

impl IntentStatus {
    pub fn label(self) -> &'static str {
        match self {
            IntentStatus::Open => "en discussion",
            IntentStatus::Proposed => "plan proposé",
            IntentStatus::Planned => "en cours",
            IntentStatus::Delivered => "livrée",
            IntentStatus::Done => "terminée",
            IntentStatus::Dropped => "abandonnée",
        }
    }

    /// L'intention est close : validée ou abandonnée.
    pub fn is_closed(self) -> bool {
        matches!(self, IntentStatus::Done | IntentStatus::Dropped)
    }
}

/// La colonne d'une tâche sur le tableau, dans l'ordre du cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Draft,
    Ready,
    Running,
    Verifying,
    Review,
    Approved,
    Merged,
}

impl Stage {
    pub const ALL: [Stage; 7] = [
        Stage::Draft,
        Stage::Ready,
        Stage::Running,
        Stage::Verifying,
        Stage::Review,
        Stage::Approved,
        Stage::Merged,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Draft => "Proposée",
            Stage::Ready => "Prête",
            Stage::Running => "En cours",
            Stage::Verifying => "Vérifie",
            Stage::Review => "Revue",
            Stage::Approved => "Approuvée",
            Stage::Merged => "Fusionnée",
        }
    }

    /// Titre de colonne sur le tableau.
    pub fn column(self) -> &'static str {
        match self {
            Stage::Draft => "Proposées",
            Stage::Ready => "Prêtes",
            Stage::Running => "En cours",
            Stage::Verifying => "Vérification",
            Stage::Review => "Revue",
            Stage::Approved => "Approuvées",
            Stage::Merged => "Fusionnées",
        }
    }

    /// Une dépendance est satisfaite quand la tâche est fusionnée : la session
    /// suivante part de la branche d'intégration, qui doit déjà avoir son code.
    /// Approuvée ne suffit pas : sa fusion peut encore échouer (conflit).
    pub fn satisfies_dependents(self) -> bool {
        self == Stage::Merged
    }
}

/// L'exception qui passe avant le reste ; une seule à la fois, la plus grave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    /// Un humain est attendu.
    Waiting,
    /// Une dépendance manque.
    Blocked,
    /// Arrêtée par un seuil ou par l'humain.
    Interrupted,
    /// Échec répété : il faut agir.
    Failed,
}

impl Flag {
    pub fn label(self) -> &'static str {
        match self {
            Flag::Waiting => "Attend ta décision",
            Flag::Blocked => "Bloquée",
            Flag::Interrupted => "Interrompue",
            Flag::Failed => "Échec",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Explorer,
    Implementer,
    Reviewer,
    BuildFixer,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Explorer => "explorer",
            Role::Implementer => "implementer",
            Role::Reviewer => "reviewer",
            Role::BuildFixer => "build-fixer",
        }
    }

    /// Le rôle tel que l'humain le lit.
    pub fn display(self) -> &'static str {
        match self {
            Role::Explorer => "Exploration",
            Role::Implementer => "Implémentation",
            Role::Reviewer => "Relecture",
            Role::BuildFixer => "Réparation du build",
        }
    }
}

/// La voie de facturation : elle change l'unité du budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// Abonnement Claude : budget en jetons.
    #[default]
    Subscription,
    /// API à l'usage : budget en cents de dollar.
    Api,
}

impl Lane {
    pub fn label(self) -> &'static str {
        match self {
            Lane::Subscription => "Ultra",
            Lane::Api => "API",
        }
    }

    /// La voie telle que l'humain la lit.
    pub fn display(self) -> &'static str {
        match self {
            Lane::Subscription => "Abonnement",
            Lane::Api => "API à l’usage",
        }
    }

    /// Formate une quantité dans l'unité de la voie.
    pub fn format(self, amount: u64) -> String {
        match self {
            Lane::Subscription => format!("{} k", (amount + 500) / 1000),
            Lane::Api => {
                let dollars = amount / 100;
                match amount % 100 {
                    0 => format!("{dollars} $"),
                    cents => format!("{dollars},{cents:02} $"),
                }
            }
        }
    }
}

/// Les six barrières de vérification, dans l'ordre.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    Build,
    Tests,
    Format,
    Review,
    Approval,
    Merge,
}

impl GateKind {
    pub const ALL: [GateKind; 6] = [
        GateKind::Build,
        GateKind::Tests,
        GateKind::Format,
        GateKind::Review,
        GateKind::Approval,
        GateKind::Merge,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Lettre affichée dans la barrière.
    pub fn letter(self) -> char {
        ['B', 'T', 'F', 'R', 'H', 'M'][self.index()]
    }

    pub fn label(self) -> &'static str {
        ["build", "tests", "format", "revue", "approbation", "fusion"][self.index()]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateState {
    #[default]
    Pending,
    Running,
    Passed,
    Failed,
    /// Attend une décision humaine.
    Waiting,
}

impl GateState {
    fn code(self) -> char {
        match self {
            GateState::Pending => '-',
            GateState::Running => 'r',
            GateState::Passed => 'o',
            GateState::Failed => 'x',
            GateState::Waiting => 'w',
        }
    }

    fn from_code(c: char) -> Option<Self> {
        Some(match c {
            '-' => GateState::Pending,
            'r' => GateState::Running,
            'o' => GateState::Passed,
            'x' => GateState::Failed,
            'w' => GateState::Waiting,
            _ => return None,
        })
    }
}

/// L'état des six barrières, sérialisé en code compact (« oooow- »).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Gates(pub [GateState; 6]);

impl Gates {
    pub fn get(&self, kind: GateKind) -> GateState {
        self.0[kind.index()]
    }

    pub fn set(&mut self, kind: GateKind, state: GateState) {
        self.0[kind.index()] = state;
    }
}

impl fmt::Display for Gates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for g in self.0 {
            write!(f, "{}", g.code())?;
        }
        Ok(())
    }
}

impl From<Gates> for String {
    fn from(g: Gates) -> String {
        g.to_string()
    }
}

impl TryFrom<String> for Gates {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        let mut gates = Gates::default();
        let chars: Vec<char> = s.chars().collect();
        if chars.len() != 6 {
            return Err(format!("code de barrières invalide : « {s} »"));
        }
        for (i, c) in chars.into_iter().enumerate() {
            gates.0[i] = GateState::from_code(c).ok_or_else(|| format!("code de barrière inconnu : « {c} »"))?;
        }
        Ok(gates)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub intent: IntentId,
    pub title: String,
    pub brief: String,
    pub role: Role,
    pub lane: Lane,
    /// Dans l'unité de la voie (jetons ou cents).
    pub budget: u64,
    #[serde(default)]
    pub spent: u64,
    #[serde(default)]
    pub depends_on: Vec<TaskId>,
    pub stage: Stage,
    #[serde(default)]
    pub flag: Option<Flag>,
    #[serde(default)]
    pub gates: Gates,
    /// Session d'agent qui la porte.
    #[serde(default)]
    pub agent: Option<String>,
    /// Ce que fait l'agent en ce moment, en une ligne.
    #[serde(default)]
    pub activity: Option<String>,
    /// Le compte rendu de la session, donné quand elle passe la tâche en revue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Le compte rendu complet de la session, son dernier message (un audit,
    /// une analyse, le détail de ce qu'elle a fait) : relevé par Atlas Editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// Ce que la tâche modifie, selon le plan : dossiers ou fichiers du dépôt.
    /// Deux tâches qui se recouvrent ne travaillent pas en même temps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touches: Vec<String>,
    /// Close sans rien fusionner, et pourquoi (« déjà fait par T-7 ») : elle
    /// ne retient plus son intention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    /// Le modèle Claude de sa session, choisi par le manager (ou l'humain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::models::ModelTier>,
    /// L'effort de réflexion de sa session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::models::Effort>,
    /// Pourquoi ce modèle et cet effort, en quelques mots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice_why: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Un chemin du dépôt tel qu'un plan le déclare, ramené à une forme unique :
/// barres obliques, sans « ./ » au début ni « / » à la fin.
pub fn normalize_path(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_start_matches("./").trim_matches('/');
    path.to_owned()
}

/// Deux chemins se recouvrent s'ils sont égaux ou si l'un contient l'autre
/// (« crates/a » et « crates/a/src/lib.rs », pas « crates/a » et « crates/ab »).
fn paths_overlap(a: &str, b: &str) -> bool {
    let within = |inner: &str, outer: &str| inner == outer || (inner.starts_with(outer) && inner[outer.len()..].starts_with('/'));
    within(a, b) || within(b, a)
}

impl Task {
    /// Une tâche minimale, pour les tests.
    #[doc(hidden)]
    pub fn new_for_tests(id: TaskId, intent: IntentId) -> Self {
        Task {
            id,
            intent,
            title: "test".into(),
            brief: String::new(),
            role: Role::Implementer,
            lane: Lane::Subscription,
            budget: 100_000,
            spent: 0,
            depends_on: Vec::new(),
            stage: Stage::Ready,
            flag: None,
            gates: Gates::default(),
            agent: None,
            activity: None,
            summary: None,
            report: None,
            touches: Vec::new(),
            closed: None,
            model: None,
            effort: None,
            choice_why: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    /// Le premier chemin que les deux tâches modifient toutes les deux. Une
    /// tâche qui ne déclare rien n'en recouvre aucune.
    pub fn overlap_with(&self, other: &Task) -> Option<&str> {
        self.touches.iter().find(|a| other.touches.iter().any(|b| paths_overlap(a, b))).map(String::as_str)
    }

    /// Retirée du plan avant d'être lancée : elle ne compte dans aucun total.
    pub fn withdrawn(&self) -> bool {
        self.closed.is_some() && self.stage == Stage::Draft
    }

    /// Finie : fusionnée, ou close sans rien à fusionner.
    pub fn done(&self) -> bool {
        self.stage == Stage::Merged || self.closed.is_some()
    }

    /// Pas encore commencée : proposée, ou lancée sans qu'aucune session l'ait
    /// prise. Un nouveau plan peut encore la remplacer.
    pub fn untouched(&self) -> bool {
        match self.stage {
            Stage::Draft => true,
            Stage::Ready => self.agent.is_none() && self.spent == 0 && self.summary.is_none(),
            _ => false,
        }
    }

    /// Ce que la session a fait, sinon ce qui se passe en ce moment.
    pub fn report(&self) -> Option<&str> {
        self.summary.as_deref().or(self.activity.as_deref())
    }

    /// Part du budget consommée, en pour cent (peut dépasser 100).
    pub fn budget_percent(&self) -> u32 {
        if self.budget == 0 {
            return 0;
        }
        ((self.spent.saturating_mul(100) + self.budget / 2) / self.budget).min(999) as u32
    }

    pub fn budget_label(&self) -> String {
        format!("{} / {}", self.lane.format(self.spent), self.lane.format(self.budget))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_tour_du_manager_coupe_se_reconnait() {
        let msg = |from: Actor| Message { from, text: "x".into(), at: 0 };
        let mut i = Intent::new_for_tests("I-1".parse().unwrap());
        i.status = IntentStatus::Open;
        i.messages = vec![msg(Actor::Human)];
        i.manager_read = 1;
        assert!(i.turn_cut_short(), "lu, jamais répondu");
        i.messages.push(msg(Actor::Manager));
        assert!(!i.turn_cut_short(), "il a répondu");
        i.messages.push(msg(Actor::Human));
        assert!(!i.turn_cut_short(), "pas encore lu : il le lira à son tour");
        i.manager_read = 3;
        assert!(i.turn_cut_short());
        i.messages.push(msg(Actor::System));
        i.manager_read = 4;
        assert!(i.turn_cut_short(), "une note d'Atlas Editor après ne change rien");
        i.status = IntentStatus::Dropped;
        assert!(!i.turn_cut_short());
    }

    #[test]
    fn gates_round_trip() {
        let mut g = Gates::default();
        g.set(GateKind::Build, GateState::Passed);
        g.set(GateKind::Tests, GateState::Running);
        g.set(GateKind::Approval, GateState::Waiting);
        assert_eq!(g.to_string(), "or--w-");
        assert_eq!(Gates::try_from("or--w-".to_owned()), Ok(g));
        assert!(Gates::try_from("oo".to_owned()).is_err());
    }

    #[test]
    fn paths_overlap_only_on_a_boundary() {
        assert_eq!(normalize_path(" .\\crates\\kage_i18n\\ "), "crates/kage_i18n");
        assert!(paths_overlap("crates/a", "crates/a/src/lib.rs"));
        assert!(paths_overlap("Cargo.lock", "Cargo.lock"));
        assert!(!paths_overlap("crates/a", "crates/ab"));
        assert!(!paths_overlap("crates/a/src", "crates/b/src"));
    }

    #[test]
    fn an_unnamed_intent_gets_a_clean_title() {
        // Vus dans la barre latérale.
        assert_eq!(
            title_from_text("j'aimerais qu'on travaille sur le vfs, l'objectif est d'avoir un filesystem complet et rapide, utilisable en production…"),
            "J'aimerais qu'on travaille sur le vfs"
        );
        assert_eq!(
            title_from_text("les recentes modifications on casser le menu de hollowfield"),
            "Les recentes modifications on casser le menu de hollowfield"
        );
        // Multi-ligne : la première ligne non vide, puis sa première phrase.
        assert_eq!(title_from_text("\n  Corrige le menu   pause. Il plante au lancement.\nDétails : …"), "Corrige le menu pause");
        assert_eq!(title_from_text("Pourquoi le build casse ? Je ne comprends pas."), "Pourquoi le build casse ?");
        // Une phrase trop courte ne fait pas un titre.
        assert_eq!(title_from_text("Fix: le build casse sous Windows"), "Fix: le build casse sous Windows");
        // Très court.
        assert_eq!(title_from_text("vfs"), "Vfs");
        assert_eq!(title_from_text("ok."), "Ok");
        assert_eq!(title_from_text("  \n "), "Sans titre");
        // Long, sans ponctuation : coupé au mot, pas sur un petit mot.
        let long = title_from_text("ajoute un système de cache pour les textures qui soit partagé entre toutes les scènes du jeu");
        assert_eq!(long, "Ajoute un système de cache pour les textures qui soit…");
        assert!(long.chars().count() <= NAME_MAX_CHARS);
    }

    #[test]
    fn a_name_wins_over_the_text() {
        let mut intent = Intent {
            id: IntentId(1),
            text: "les recentes modifications on casser le menu de hollowfield".into(),
            author: Actor::Human,
            status: IntentStatus::Open,
            created_at: 0,
            tasks: Vec::new(),
            messages: Vec::new(),
            manager_read: 0,
            finished_at: None,
            name: None,
            named_by: None,
            milestone: None,
            budget: None,
        };
        assert!(intent.may_rename(&Actor::Manager));
        intent.name = Some("Corriger le menu Hollowfield".into());
        intent.named_by = Some(Actor::Human);
        assert_eq!(intent.title(), "Corriger le menu Hollowfield");
        assert!(!intent.may_rename(&Actor::Manager), "le nom de l’humain reste");
        assert!(intent.may_rename(&Actor::Human));
        assert!(!intent.may_rename(&Actor::System));
        // Les journaux d'avant les noms se relisent sans.
        let json = serde_json::to_value(&intent).unwrap();
        assert_eq!(json["named_by"], "human");
        let old: Intent = serde_json::from_str(r#"{"id":"I-2","text":"x","author":"human","status":"open","created_at":0}"#).unwrap();
        assert_eq!((old.name, old.named_by), (None, None));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  « Système de fichiers   virtuel »  ").as_deref(), Some("Système de fichiers virtuel"));
        assert_eq!(clean_name("Tests des règles de pluriel.").as_deref(), Some("Tests des règles de pluriel"));
        assert_eq!(clean_name("  \" \" "), None);
        assert!(clean_name(&"mot ".repeat(40)).is_some_and(|n| n.chars().count() <= NAME_MAX_CHARS && n.ends_with('…')));
    }

    #[test]
    fn lane_formats() {
        assert_eq!(Lane::Subscription.format(310_000), "310 k");
        assert_eq!(Lane::Api.format(480), "4,80 $");
        assert_eq!(Lane::Api.format(400), "4 $");
    }
}
