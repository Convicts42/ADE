//! Le budget d'une intention : un plafond en part de la semaine Claude, que
//! l'humain fixe (10 % par défaut). Atlas Editor estime ce qu'un plan va
//! consommer avant que l'humain ne le lance, compte ce que l'intention a pris
//! (manager, sessions, relectures) et ne lance plus rien pour elle au plafond.
//!
//! Le plafond se compte sur Claude, l'abonnement que consomment les sessions.
//! Ce que prend Codex (manager et relecture, par défaut) est montré à côté,
//! dans la fenêtre de son forfait.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::cost::{Ledger, Provider, Totals};
use crate::ids::IntentId;
use crate::models::{self, ModelTier};
use crate::quota::{Rate, format_percent};
use crate::state::ProjectState;
use crate::work::{Lane, Stage, Task};

/// Plafond par défaut d'une intention, en % de la semaine Claude.
pub const DEFAULT_CAP: u8 = 10;
pub const MAX_CAP: u8 = 100;
/// Les plafonds proposés en un clic.
pub const CAP_CHOICES: [u8; 5] = [2, 5, 10, 20, 50];
/// À cette part du plafond, Atlas Editor prévient (une fois).
pub const WARN_SHARE: f64 = 0.8;
/// Au-delà de cette part, les agents encore au travail sont arrêtés.
pub const STOP_SHARE: f64 = 1.15;

/// Ce qu'une session consomme vraiment de son budget, tant que le projet ne
/// l'a pas mesuré : 15 à 25 % sur les premiers projets (décembre 2026).
pub const DEFAULT_SPEND_RATIO: f64 = 0.3;
/// Tâches terminées qu'il faut avant de croire la mesure du projet.
const SPEND_SAMPLES: usize = 5;
/// Une relecture croisée (jetons hors cache), mesurée : 35 à 55 k.
pub const REVIEW_TOKENS: u64 = 45_000;
/// Un tour du manager (jetons hors cache).
pub const MANAGER_RUN_TOKENS: u64 = 50_000;
/// Tours du manager pour une intention : plan, réponses, bilan (4 en moyenne).
pub const MANAGER_RUNS: u64 = 4;

/// Le budget d'une intention.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IntentBudget {
    /// Plafond, en % de la semaine Claude ; 0 : sans plafond.
    pub cap: u8,
    /// Le plafond a été atteint à cet instant ; plus rien ne part pour elle
    /// tant que l'humain ne le relève pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_at: Option<u64>,
}

impl IntentBudget {
    pub fn capped(&self) -> bool {
        self.cap > 0
    }

    pub fn reached(&self) -> bool {
        self.capped() && self.reached_at.is_some()
    }
}

/// « 10 % de la semaine », « sans plafond ».
pub fn cap_label(cap: u8) -> String {
    if cap == 0 { "sans plafond".to_owned() } else { format!("{cap} % de la semaine") }
}

/// Ce que vaut un point de limite pour chaque fournisseur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rates {
    pub claude: Rate,
    pub codex: Rate,
}

impl Rates {
    /// Mesurés sur ce projet seulement.
    pub fn of(ledger: &Ledger) -> Self {
        Rates { claude: ledger.rate(Provider::Claude), codex: ledger.rate(Provider::Codex) }
    }

    pub fn get(&self, provider: Provider) -> Rate {
        match provider {
            Provider::Claude => self.claude,
            Provider::Codex => self.codex,
        }
    }
}

/// Une consommation (réelle ou estimée) en unités, et en part des limites.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Share {
    pub claude_units: u64,
    pub codex_units: u64,
    /// En % de la semaine Claude : ce qui se compare au plafond.
    pub claude: f64,
    /// En % de la fenêtre de référence de Codex.
    pub codex: f64,
    /// Les deux mesures sont réelles (sinon des valeurs par défaut).
    pub measured: bool,
}

impl Share {
    pub fn new(claude_units: u64, codex_units: u64, rates: &Rates) -> Self {
        Share {
            claude_units,
            codex_units,
            claude: rates.claude.percent(claude_units),
            codex: rates.codex.percent(codex_units),
            measured: rates.claude.measured,
        }
    }

    pub fn of(totals: &Totals, rates: &Rates) -> Self {
        Self::new(totals.claude_units, totals.codex_units, rates)
    }

    pub fn plus(&self, other: &Share, rates: &Rates) -> Self {
        Self::new(self.claude_units + other.claude_units, self.codex_units + other.codex_units, rates)
    }

    /// « 3 % de la semaine Claude · 1,2 % des 30 jours Codex ».
    pub fn label(&self, rates: &Rates) -> String {
        let mut parts = Vec::new();
        if self.claude_units > 0 || self.codex_units == 0 {
            parts.push(format!("{} de la {} Claude", format_percent(self.claude), rates.claude.window_label()));
        }
        if self.codex_units > 0 {
            let window = match rates.codex.window {
                "thirty_day" => "des 30 jours",
                _ => "de la semaine",
            };
            parts.push(format!("{} {window} Codex", format_percent(self.codex)));
        }
        let rough = if self.measured { "" } else { " (estimation grossière : Atlas Editor n’a pas encore vu ta limite bouger)" };
        format!("{}{rough}", parts.join(" · "))
    }
}

/// Le plafond effectif d'une intention (0 : sans plafond).
pub fn cap(state: &ProjectState, intent: IntentId) -> u8 {
    state.intents.get(&intent).and_then(|i| i.budget).map_or(0, |b| b.cap)
}

/// Le plafond de l'intention est atteint : plus rien ne part pour elle.
pub fn reached(state: &ProjectState, intent: IntentId) -> bool {
    state.intents.get(&intent).and_then(|i| i.budget).is_some_and(|b| b.reached())
}

/// Ce que l'intention a consommé : en mémoire, plus ce qui est passé dans l'histoire.
pub fn spent(state: &ProjectState, intent: IntentId) -> Totals {
    let mut totals = state.costs.intents.get(&intent).copied().unwrap_or_default();
    if let Some(chapter) = state.chapters.get(&intent) {
        totals.merge(&chapter.totals);
    }
    totals
}

/// Ce qu'une session consomme vraiment de son budget sur ce projet : mesuré
/// sur les tâches terminées, sinon une valeur prudente.
pub fn spend_ratio(state: &ProjectState) -> f64 {
    let done: Vec<(u64, u64)> = state
        .tasks
        .values()
        .filter(|t| t.lane == Lane::Subscription && t.budget > 0 && (t.stage == Stage::Merged || t.stage >= Stage::Review))
        .filter_map(|t| state.costs.tasks.get(&t.id).map(|c| (c.claude_tokens, t.budget)))
        .filter(|(spent, _)| *spent > 0)
        .collect();
    if done.len() < SPEND_SAMPLES {
        return DEFAULT_SPEND_RATIO;
    }
    let (spent, budget) = done.iter().fold((0u64, 0u64), |(s, b), (x, y)| (s + x, b + y));
    (spent as f64 / budget.max(1) as f64).clamp(0.1, 1.5)
}

/// Ce que va probablement consommer un plan : ses sessions (leur budget, à la
/// mesure de ce que les sessions du projet en prennent vraiment, au modèle
/// choisi), une relecture par tâche et les tours du manager.
pub fn estimate(state: &ProjectState, tasks: &[&Task], rates: &Rates) -> Share {
    let ratio = spend_ratio(state);
    let policy = &state.policy;
    let (mut claude, mut codex) = (0u64, 0u64);
    for t in tasks.iter().filter(|t| t.lane == Lane::Subscription) {
        let choice = models::Choice::resolve(t.model, t.effort, 0, policy.max_model, policy.max_effort);
        claude += (t.budget as f64 * ratio * choice.model.weight()).round() as u64;
    }
    let mut add = |provider: Provider, units: u64| match provider {
        Provider::Claude => claude += units,
        Provider::Codex => codex += units,
    };
    // Un manager ou un relecteur Claude tourne sur Opus (ZYVRO_MANAGER_MODEL, ZYVRO_REVIEWER_MODEL).
    let on = |provider: Provider, tokens: u64| if provider == Provider::Claude { (tokens as f64 * ModelTier::Opus.weight()) as u64 } else { tokens };
    add(policy.reviewer, on(policy.reviewer, REVIEW_TOKENS * tasks.len() as u64));
    add(policy.manager, on(policy.manager, MANAGER_RUN_TOKENS * MANAGER_RUNS));
    Share::new(claude, codex, rates)
}

/// Où en est une intention par rapport à son plafond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Standing {
    pub cap: u8,
    pub spent: Share,
    /// Part du plafond consommée (1,0 = plafond atteint).
    pub used: f64,
}

/// Où en est l'intention, avec ce que ses agents en cours ont déjà consommé
/// sans l'avoir encore journalisé (`live`, en unités Claude et Codex).
pub fn standing(state: &ProjectState, intent: IntentId, live: (u64, u64), rates: &Rates) -> Option<Standing> {
    let cap = cap(state, intent);
    if cap == 0 {
        return None;
    }
    let totals = spent(state, intent);
    let spent = Share::new(totals.claude_units + live.0, totals.codex_units + live.1, rates);
    Some(Standing { cap, spent, used: spent.claude / f64::from(cap) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{Run, RunOutcome, RunRole, Tokens};
    use crate::event::{Event, EventKind};
    use crate::actor::Actor;
    use crate::quota::Rate;

    fn rates() -> Rates {
        let measured = |provider, window, units_per_percent| Rate { provider, window, units_per_percent, measured: true };
        Rates { claude: measured(Provider::Claude, "seven_day", 1_000_000), codex: measured(Provider::Codex, "thirty_day", 70_000) }
    }

    #[test]
    fn an_intention_counts_every_agent_against_its_cap() {
        let mut s = ProjectState::default();
        let mut apply = |kind: EventKind| {
            let seq = s.seq + 1;
            s.apply(&Event { seq, at: seq, actor: Actor::System, tool: None, kind });
        };
        let run = |provider, role, model: &str, input| Run {
            provider,
            role,
            agent: "a".into(),
            task: None,
            intent: Some("I-1".into()),
            model: Some(model.into()),
            effort: None,
            started_at: 0,
            ended_at: 1,
            tokens: Tokens { input, ..Tokens::default() },
            cost_cents: None,
            turns: None,
            outcome: RunOutcome::Done,
        };
        let mut intent = crate::work::Intent::new_for_tests(IntentId(1));
        intent.budget = Some(IntentBudget { cap: 5, reached_at: None });
        apply(EventKind::IntentSubmitted { intent });
        apply(EventKind::RunRecorded { run: run(Provider::Claude, RunRole::Session, "claude-opus-5-5", 1_000_000) });
        apply(EventKind::RunRecorded { run: run(Provider::Codex, RunRole::Manager, "gpt-6", 140_000) });
        let st = standing(&s, IntentId(1), (500_000, 0), &rates()).unwrap();
        assert_eq!(st.spent.claude, 2.5, "1 M d'Opus (2 points) et 500 k de Sonnet en cours");
        assert_eq!(st.used, 0.5);
        assert_eq!(st.spent.codex, 2.0);
        assert_eq!(st.spent.label(&rates()), "2,5 % de la semaine Claude · 2 % des 30 jours Codex");
        assert!(standing(&s, IntentId(2), (0, 0), &rates()).is_none());
    }

    #[test]
    fn a_plan_is_estimated_from_what_sessions_really_spend() {
        let s = ProjectState::default();
        let task = |budget, model| {
            let mut t = Task::new_for_tests(crate::ids::TaskId(1), IntentId(1));
            t.budget = budget;
            t.model = model;
            t
        };
        let (a, b) = (task(1_000_000, Some(ModelTier::Sonnet)), task(1_000_000, Some(ModelTier::Opus)));
        let e = estimate(&s, &[&a, &b], &rates());
        // 30 % de 1 M en Sonnet + 30 % de 1 M en Opus ; relectures et manager sur Codex.
        assert_eq!(e.claude_units, 300_000 + 600_000);
        assert_eq!(e.codex_units, 2 * REVIEW_TOKENS + MANAGER_RUNS * MANAGER_RUN_TOKENS);
        assert_eq!(format_percent(e.claude), "0,9 %");
    }
}
