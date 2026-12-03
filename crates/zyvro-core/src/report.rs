//! Le rapport du retour : ce qui s'est passé pendant que l'humain n'était pas
//! là. Livré, fusionné, poussé, arrêté, ce qui l'attend, et ce que ça a coûté.
//! Construit depuis l'état (le travail récent y est toujours : il ne quitte la
//! mémoire qu'au bout d'une semaine).

use std::collections::BTreeMap;

use crate::budget::{Rates, Share};
use crate::cost::Provider;
use crate::decision::DecisionKind;
use crate::ids::{DecisionId, IntentId, MilestoneId, TaskId};
use crate::roadmap::MilestoneStatus;
use crate::state::ProjectState;
use crate::work::{IntentStatus, Stage};
use crate::Actor;

/// Une absence plus courte ne mérite pas de rapport.
pub const AWAY_MS: u64 = 30 * 60_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub since: u64,
    pub until: u64,
    /// Intentions livrées, qui attendent ta validation.
    pub delivered: Vec<(IntentId, String)>,
    /// Jalons atteints.
    pub reached: Vec<(MilestoneId, String)>,
    /// Tâches fusionnées : (tâche, titre, intention).
    pub merged: Vec<(TaskId, String, IntentId)>,
    /// Pushes vers le dépôt distant et leur CI, en une ligne.
    pub pushed: Vec<(IntentId, String)>,
    /// Ce qui s'est arrêté : échecs, plafonds, chien de garde.
    pub stopped: Vec<(DecisionId, DecisionKind, String)>,
    /// Les décisions qui t'attendent, toutes.
    pub waiting: usize,
    /// Ce qu'Atlas Editor a fait seul.
    pub notices: Vec<(u64, String)>,
    /// Lancements d'agents pendant l'absence.
    pub runs: usize,
    pub spent: Share,
    /// Les intentions qui ont le plus consommé.
    pub costliest: Vec<(IntentId, String, Share)>,
}

impl Report {
    /// Rien ne s'est passé qui vaille d'être montré.
    pub fn is_empty(&self) -> bool {
        self.delivered.is_empty() && self.reached.is_empty() && self.merged.is_empty() && self.pushed.is_empty() && self.stopped.is_empty() && self.runs == 0
    }

    /// « 3 tâches fusionnées · 1 intention livrée · 2 arrêts · 4 % de ta semaine Claude ».
    pub fn headline(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n > 1 { many } else { one });
        let mut parts = Vec::new();
        if !self.delivered.is_empty() {
            parts.push(plural(self.delivered.len(), "intention livrée", "intentions livrées"));
        }
        if !self.merged.is_empty() {
            parts.push(plural(self.merged.len(), "tâche fusionnée", "tâches fusionnées"));
        }
        if !self.reached.is_empty() {
            parts.push(plural(self.reached.len(), "jalon atteint", "jalons atteints"));
        }
        if !self.stopped.is_empty() {
            parts.push(plural(self.stopped.len(), "arrêt", "arrêts"));
        }
        if self.runs > 0 {
            parts.push(format!("{} de ta semaine Claude", crate::quota::format_percent(self.spent.claude)));
        }
        if parts.is_empty() {
            return "Rien de neuf".to_owned();
        }
        parts.join(" · ")
    }
}

/// Ce qui s'est passé entre `since` et `until`.
pub fn report(s: &ProjectState, since: u64, until: u64, rates: &Rates) -> Report {
    let during = |at: u64| at >= since && at <= until;
    let intent_title = |id: IntentId| s.intents.get(&id).map(|i| i.title()).or_else(|| s.chapters.get(&id).map(|c| c.title.clone())).unwrap_or_else(|| id.to_string());

    let delivered = s
        .intents
        .values()
        .filter(|i| i.status == IntentStatus::Delivered && i.finished_at.is_some_and(during))
        .map(|i| (i.id, i.title()))
        .collect();
    let reached = s
        .roadmap
        .iter()
        .filter(|m| m.status == MilestoneStatus::Reached && m.closed.as_ref().is_some_and(|c| during(c.at)))
        .map(|m| (m.id, m.title.clone()))
        .collect();
    let merged = s.tasks.values().filter(|t| t.stage == Stage::Merged && during(t.updated_at)).map(|t| (t.id, t.title.clone(), t.intent)).collect();
    let pushed = s.publications.values().filter(|p| during(p.at)).map(|p| (p.intent, p.summary())).collect();
    let stopped = s
        .decisions
        .values()
        .filter(|d| d.requested_by == Actor::System && during(d.created_at))
        .filter(|d| matches!(d.kind, DecisionKind::Fail | DecisionKind::Stuck | DecisionKind::Budget))
        .map(|d| (d.id, d.kind, d.title.clone()))
        .collect();
    let notices = s.notices.iter().filter(|n| during(n.at)).map(|n| (n.at, n.text.clone())).collect();

    let runs: Vec<_> = s.costs.recent.iter().filter(|r| during(r.ended_at)).collect();
    let (mut claude, mut codex) = (0u64, 0u64);
    let mut by_intent: BTreeMap<IntentId, (u64, u64)> = BTreeMap::new();
    for r in &runs {
        let units = r.units();
        let entry = r.intent_id().map(|i| by_intent.entry(i).or_default());
        match r.provider {
            Provider::Claude => {
                claude += units;
                if let Some(e) = entry {
                    e.0 += units;
                }
            }
            Provider::Codex => {
                codex += units;
                if let Some(e) = entry {
                    e.1 += units;
                }
            }
        }
    }
    let mut costliest: Vec<(IntentId, String, Share)> = by_intent.into_iter().map(|(i, (c, x))| (i, intent_title(i), Share::new(c, x, rates))).collect();
    costliest.sort_by_key(|(_, _, share)| std::cmp::Reverse(share.claude_units));
    costliest.truncate(3);

    Report {
        since,
        until,
        delivered,
        reached,
        merged,
        pushed,
        stopped,
        waiting: s.open_decisions().count(),
        notices,
        runs: runs.len(),
        spent: Share::new(claude, codex, rates),
        costliest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{Run, RunOutcome, RunRole, Tokens};
    use crate::event::{Event, EventKind};
    use crate::work::{Intent, Task};

    #[test]
    fn the_report_tells_what_happened_while_away() {
        let mut s = ProjectState::default();
        let mut seq = 0;
        let mut apply = |s: &mut ProjectState, at: u64, kind: EventKind| {
            seq += 1;
            s.apply(&Event { seq, at, actor: Actor::System, tool: None, kind });
        };
        let mut intent = Intent::new_for_tests(IntentId(1));
        intent.name = Some("Cache des textures".into());
        apply(&mut s, 10, EventKind::IntentSubmitted { intent });
        let mut task = Task::new_for_tests(TaskId(1), IntentId(1));
        task.title = "Cache LRU".into();
        apply(&mut s, 10, EventKind::PlanCommitted { intent: IntentId(1), tasks: vec![task], proposed: false, replaces: Vec::new() });
        let rates = Rates::of(&s.costs);
        assert!(report(&s, 100, 200, &rates).is_empty());

        let merged = crate::event::TaskPatch { stage: Some(Stage::Merged), ..Default::default() };
        apply(&mut s, 150, EventKind::TaskUpdated { task: TaskId(1), patch: merged });
        let run = Run {
            provider: Provider::Claude, role: RunRole::Session, agent: "t-1".into(), task: Some("T-1".into()), intent: Some("I-1".into()),
            model: Some("sonnet".into()), effort: None, started_at: 120, ended_at: 140,
            tokens: Tokens { input: 2_000_000, ..Tokens::default() }, cost_cents: None, turns: None, outcome: RunOutcome::Done,
        };
        apply(&mut s, 140, EventKind::RunRecorded { run });
        apply(&mut s, 160, EventKind::IntentStatusChanged { intent: IntentId(1), status: IntentStatus::Delivered });
        apply(&mut s, 170, EventKind::Notice { text: "Feuille de route : I-2 ouverte".into() });

        let r = report(&s, 100, 200, &rates);
        assert_eq!(r.merged, vec![(TaskId(1), "Cache LRU".to_owned(), IntentId(1))]);
        assert_eq!(r.delivered, vec![(IntentId(1), "Cache des textures".to_owned())]);
        assert_eq!(r.runs, 1);
        assert_eq!(r.spent.claude, 2.0, "2 M de Sonnet, 1 M par point par défaut");
        assert_eq!(r.costliest[0].1, "Cache des textures");
        assert_eq!(r.notices.len(), 1);
        assert_eq!(r.headline(), "1 intention livrée · 1 tâche fusionnée · 2 % de ta semaine Claude");
        assert!(report(&s, 180, 200, &rates).is_empty(), "plus tard, rien de neuf");
    }
}
