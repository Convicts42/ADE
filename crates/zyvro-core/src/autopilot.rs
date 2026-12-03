//! Le pilote automatique : « mène les jalons de “Maintenant” cette nuit, sans
//! dépasser 15 % de ma semaine ». Atlas Editor ouvre le jalon suivant, lance
//! son plan s'il tient sous le plafond de l'intention, et passe au suivant
//! quand une intention est livrée et remplit ses critères. Il ne valide rien à
//! la place de l'humain : les livraisons l'attendent, au retour.

use crate::budget::{Rates, Share};
use crate::cost::Provider;
use crate::ids::MilestoneId;
use crate::roadmap::{self as rm, Horizon, Milestone, MilestoneStatus};
use crate::state::ProjectState;
use crate::work::IntentStatus;

/// Les budgets proposés en un clic, en % de la semaine Claude.
pub const BUDGET_CHOICES: [u8; 4] = [5, 10, 15, 25];
/// Les heures d'arrêt proposées (heure locale).
pub const STOP_HOURS: [u8; 3] = [7, 8, 9];

/// Un pilote en cours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Autopilot {
    /// Ce qu'il peut consommer en tout, en % de la semaine Claude.
    pub budget: u8,
    pub started_at: u64,
    /// Il s'arrête à cette heure (ms Unix), s'il y en a une.
    pub until: Option<u64>,
    /// Les unités Claude déjà consommées par le projet à son départ.
    pub claude_units_at_start: u64,
    pub codex_units_at_start: u64,
}

impl Autopilot {
    /// Ce qu'il a consommé depuis son départ (tout le projet).
    pub fn spent(&self, state: &ProjectState, rates: &Rates) -> Share {
        let total = &state.costs.total;
        Share::new(
            total.units(Provider::Claude).saturating_sub(self.claude_units_at_start),
            total.units(Provider::Codex).saturating_sub(self.codex_units_at_start),
            rates,
        )
    }
}

/// Une étape « livrée » pendant le pilote : une de ses intentions est livrée
/// (en attente de ta validation) et tous ses critères sont constatés atteints.
/// Pour le pilote, elle ne retient plus celles qui en dépendent.
pub fn delivered(state: &ProjectState, m: &Milestone) -> bool {
    m.status == MilestoneStatus::Active
        && m.criteria_met()
        && m.intents.iter().filter_map(|i| state.intents.get(i)).any(|i| i.status == IntentStatus::Delivered)
}

/// Les jalons dont `m` dépend et qui retiennent encore son départ : non
/// atteints, sauf, pendant un pilote, ceux qui sont livrés.
pub fn waiting_deps(state: &ProjectState, m: &Milestone) -> Vec<MilestoneId> {
    let unmet = rm::unmet_deps(&state.roadmap, m);
    if state.autopilot.is_none() {
        return unmet;
    }
    unmet.into_iter().filter(|d| state.milestone(*d).is_none_or(|dep| !delivered(state, dep))).collect()
}

/// Le prochain jalon à ouvrir pendant un pilote : le premier de « Maintenant »
/// jamais commencé dont les dépendances sont atteintes ou livrées, quand plus
/// rien n'est en cours (une livraison qui attend ta validation n'est pas « en cours »).
pub fn next(state: &ProjectState) -> Option<&Milestone> {
    let busy = state.intents.values().any(|i| matches!(i.status, IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned));
    if busy {
        return None;
    }
    rm::in_horizon(&state.roadmap, Horizon::Now).find(|m| m.status == MilestoneStatus::Active && m.intents.is_empty() && waiting_deps(state, m).is_empty())
}

/// Le pilote a de quoi faire : une intention est en cours, ou un jalon de
/// « Maintenant » est prêt à partir.
pub fn has_work(state: &ProjectState) -> bool {
    let busy = state.intents.values().any(|i| matches!(i.status, IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned));
    busy || next(state).is_some()
}

/// Pourquoi le pilote n'a rien à faire, en une phrase qui dit quoi faire.
pub fn idle_reason(state: &ProjectState) -> String {
    let proposed: Vec<String> = state.roadmap.iter().filter(|m| m.status == MilestoneStatus::Proposed).map(|m| m.id.to_string()).collect();
    if !proposed.is_empty() {
        return format!("le manager propose {} : garde ceux à mener (Feuille de route), le pilote les prendra", proposed.join(", "));
    }
    let open: Vec<&Milestone> = state.roadmap.iter().filter(|m| m.status == MilestoneStatus::Active).collect();
    let now: Vec<&&Milestone> = open.iter().filter(|m| m.horizon == Horizon::Now).collect();
    if let Some(m) = now.iter().find(|m| m.intents.is_empty()) {
        let deps: Vec<String> = waiting_deps(state, m).iter().map(ToString::to_string).collect();
        return format!("{} « {} » attend {} : atteins-les d’abord", m.id, m.title, deps.join(", "));
    }
    match open.iter().find(|m| m.horizon != Horizon::Now && m.intents.is_empty()) {
        Some(m) => format!("aucun jalon de « Maintenant » n’est prêt ; {} « {} » est en « {} » : monte-le en « Maintenant »", m.id, m.title, m.horizon.label()),
        None => "aucun jalon de « Maintenant » n’est prêt ; ajoute-en un à la feuille de route".to_owned(),
    }
}

/// Pourquoi le pilote doit s'arrêter maintenant, s'il le doit.
pub fn stop_reason(state: &ProjectState, now: u64, rates: &Rates) -> Option<String> {
    let pilot = state.autopilot?;
    let spent = pilot.spent(state, rates);
    if spent.claude >= f64::from(pilot.budget) {
        return Some(format!("son budget est atteint ({} de ta semaine Claude sur {} %)", crate::quota::format_percent(spent.claude), pilot.budget));
    }
    if pilot.until.is_some_and(|u| now >= u) {
        return Some("c’est l’heure d’arrêt que tu as choisie".to_owned());
    }
    let busy = state.intents.values().any(|i| matches!(i.status, IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned));
    if !busy && next(state).is_none() {
        return Some(idle_reason(state));
    }
    None
}

/// Le plan proposé d'une intention part seul pendant le pilote : il tient sous
/// le plafond de l'intention et dans ce qui reste du budget du pilote.
pub fn may_launch(state: &ProjectState, estimate: &Share, spent_by_intent: &Share, cap: u8, rates: &Rates) -> bool {
    let Some(pilot) = state.autopilot else { return false };
    let left = f64::from(pilot.budget) - pilot.spent(state, rates).claude;
    let under_cap = cap == 0 || spent_by_intent.claude + estimate.claude <= f64::from(cap);
    under_cap && estimate.claude <= left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::Actor;
    use crate::event::{Event, EventKind};
    use crate::ids::IntentId;
    use crate::roadmap::{Criterion, Milestone};
    use crate::work::Intent;

    fn milestone(id: u32, depends_on: Vec<MilestoneId>) -> Milestone {
        Milestone {
            id: MilestoneId(id),
            title: format!("Jalon {id}"),
            goal: String::new(),
            scope: String::new(),
            criteria: vec![Criterion { text: "ça marche".into(), met: false, evidence: None }],
            depends_on,
            status: MilestoneStatus::Active,
            horizon: Horizon::Now,
            by: Actor::Human,
            at: 0,
            intents: Vec::new(),
            progress: Vec::new(),
            closed: None,
            revisions: 0,
        }
    }

    #[test]
    fn the_roadmap_runs_dry_when_only_later_or_nothing_is_left() {
        let mut s = ProjectState::default();
        assert!(!rm::runs_dry(&s.roadmap, None), "vide : elle n'a jamais commencé");
        let mut seq = 0;
        let mut apply = |s: &mut ProjectState, kind: EventKind| {
            seq += 1;
            s.apply(&Event { seq, at: seq, actor: Actor::Human, tool: None, kind });
        };
        apply(&mut s, EventKind::MilestoneAdded { milestone: milestone(1, Vec::new()) });
        assert!(!rm::runs_dry(&s.roadmap, None));
        assert!(rm::runs_dry(&s.roadmap, Some(MilestoneId(1))), "R-1 est le dernier ouvert");
        let mut later = milestone(2, Vec::new());
        later.horizon = Horizon::Later;
        apply(&mut s, EventKind::MilestoneAdded { milestone: later });
        assert!(rm::runs_dry(&s.roadmap, Some(MilestoneId(1))), "« Plus tard » ne compte pas");
        let mut proposed = milestone(3, Vec::new());
        proposed.status = MilestoneStatus::Proposed;
        apply(&mut s, EventKind::MilestoneAdded { milestone: proposed });
        assert!(!rm::runs_dry(&s.roadmap, Some(MilestoneId(1))), "des propositions attendent déjà");
        assert!(idle_reason(&s).starts_with("le manager propose R-3"));
    }

    #[test]
    fn a_pilot_with_nothing_in_now_says_what_to_move() {
        let mut s = ProjectState::default();
        let mut later = milestone(11, Vec::new());
        later.title = "Réaliser les plugins dynamiques".into();
        later.horizon = Horizon::Later;
        s.apply(&Event { seq: 1, at: 1, actor: Actor::Human, tool: None, kind: EventKind::MilestoneAdded { milestone: later } });
        assert!(!has_work(&s));
        assert_eq!(idle_reason(&s), "aucun jalon de « Maintenant » n’est prêt ; R-11 « Réaliser les plugins dynamiques » est en « Plus tard » : monte-le en « Maintenant »");
        let refused = crate::tools::execute(&s, &Actor::Human, crate::tools::AUTOPILOT, serde_json::json!({ "action": "start", "budget": 25 }), 2);
        assert!(refused.is_err());
    }

    #[test]
    fn a_delivered_milestone_lets_the_next_one_start_during_the_pilot_only() {
        let mut s = ProjectState::default();
        let mut seq = 0;
        let mut apply = |s: &mut ProjectState, kind: EventKind| {
            seq += 1;
            s.apply(&Event { seq, at: seq, actor: Actor::Human, tool: None, kind });
        };
        apply(&mut s, EventKind::MilestoneAdded { milestone: milestone(1, Vec::new()) });
        apply(&mut s, EventKind::MilestoneAdded { milestone: milestone(2, vec![MilestoneId(1)]) });
        let mut intent = Intent::new_for_tests(IntentId(1));
        intent.milestone = Some(MilestoneId(1));
        apply(&mut s, EventKind::IntentSubmitted { intent });
        apply(&mut s, EventKind::IntentStatusChanged { intent: IntentId(1), status: IntentStatus::Delivered });
        apply(&mut s, EventKind::MilestoneChecked { id: MilestoneId(1), intent: Some(IntentId(1)), checks: vec![crate::roadmap::CriterionCheck { criterion: 1, met: true, evidence: "vu".into() }] });
        let m2 = s.milestone(MilestoneId(2)).unwrap().clone();
        assert_eq!(waiting_deps(&s, &m2), vec![MilestoneId(1)], "sans pilote, R-1 doit être atteint");
        apply(&mut s, EventKind::AutopilotStarted { budget: 15, until: None });
        assert!(waiting_deps(&s, &m2).is_empty(), "pendant le pilote, R-1 livré suffit");
        assert_eq!(next(&s).map(|m| m.id), Some(MilestoneId(2)));
        let rates = Rates::of(&s.costs);
        assert_eq!(stop_reason(&s, 10, &rates), None);
        // Un plan de 2 % part seul sous un plafond de 10 % ; pas un de 12 %.
        let share = |claude: f64| Share { claude, ..Share::default() };
        assert!(may_launch(&s, &share(2.0), &share(0.5), 10, &rates));
        assert!(!may_launch(&s, &share(12.0), &share(0.0), 10, &rates), "au-delà du plafond");
        assert!(!may_launch(&s, &share(16.0), &share(0.0), 0, &rates), "au-delà du budget du pilote");
        // Le pilote a consommé son budget : il s'arrête.
        let run = crate::cost::Run {
            provider: Provider::Claude, role: crate::cost::RunRole::Session, agent: "t-1".into(), task: None, intent: Some("I-2".into()),
            model: Some("sonnet".into()), effort: None, started_at: 1, ended_at: 2,
            tokens: crate::cost::Tokens { input: 15_000_000, ..Default::default() }, cost_cents: None, turns: None, outcome: crate::cost::RunOutcome::Done,
        };
        apply(&mut s, EventKind::RunRecorded { run });
        assert!(stop_reason(&s, 10, &rates).is_some_and(|r| r.starts_with("son budget est atteint")));
        apply(&mut s, EventKind::AutopilotStopped { reason: "à ta demande".into() });
        assert!(s.autopilot.is_none());
        assert!(!may_launch(&s, &share(0.1), &share(0.0), 10, &rates), "sans pilote, rien ne part seul");
    }
}
