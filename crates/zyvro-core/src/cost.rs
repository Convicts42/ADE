//! Les coûts : ce que chaque lancement d'agent a consommé, et ce que les
//! abonnements disent de leurs limites.
//!
//! « Les coûts comme un compteur de vitesse » : des chiffres sobres, des
//! jauges grises qui ne prennent la couleur qu'au-delà d'un seuil. Rien n'est
//! estimé ici : les jetons et le coût équivalent viennent des CLI elles-mêmes.
//!
//! Sobre en mémoire sur des années : l'état garde des totaux par jour et par
//! tâche, et seulement les derniers lancements ; le détail reste dans le journal.

use std::collections::{BTreeMap, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::{IntentId, TaskId};
use crate::quota::{Calibration, Rate};
use crate::text::local_day;

/// Lancements gardés en détail en mémoire.
pub const RECENT_RUNS: usize = 200;
/// Au-delà, Atlas Editor demande avant de lancer d'autres sessions sur cet abonnement.
pub const QUOTA_ASK_PERCENT: u8 = 90;
/// Au-delà, la jauge se colore et le manager est prévenu qu'il doit découper court.
pub const QUOTA_WARN_PERCENT: u8 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Claude Code (abonnement Claude, ou API Anthropic).
    Claude,
    /// Codex CLI (forfait ChatGPT).
    Codex,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Codex => "Codex",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunRole {
    Manager,
    Session,
    /// La relecture croisée d'une tâche.
    Reviewer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Done,
    Failed,
    /// Arrêté par Atlas Editor (fermeture, budget).
    Stopped,
}

/// Jetons d'un lancement, par nature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Tokens {
    /// Entrée hors cache.
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    /// Entrée relue depuis le cache (bon marché).
    #[serde(default)]
    pub cache_read: u64,
    /// Entrée écrite dans le cache.
    #[serde(default)]
    pub cache_write: u64,
}

impl Tokens {
    /// Ce qui compte vraiment : tout sauf les relectures de cache.
    pub fn billable(&self) -> u64 {
        self.input + self.output + self.cache_write
    }

    pub fn add(&mut self, other: &Tokens) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }

    /// Ce qui manque à `self` pour atteindre `later` (jamais négatif).
    pub fn growth_to(&self, later: &Tokens) -> Tokens {
        Tokens {
            input: later.input.saturating_sub(self.input),
            output: later.output.saturating_sub(self.output),
            cache_read: later.cache_read.saturating_sub(self.cache_read),
            cache_write: later.cache_write.saturating_sub(self.cache_write),
        }
    }

    /// L'usage d'un message ou d'un résultat de Claude Code (`usage`).
    pub fn from_claude(usage: &Value) -> Self {
        let n = |k: &str| usage[k].as_u64().unwrap_or(0);
        Tokens {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
        }
    }

    /// L'usage d'un tour de Codex (`turn.completed`) : son entrée compte
    /// aussi ce qui vient du cache.
    pub fn from_codex(usage: &Value) -> Self {
        let n = |k: &str| usage[k].as_u64().unwrap_or(0);
        let cached = n("cached_input_tokens");
        Tokens {
            input: n("input_tokens").saturating_sub(cached),
            output: n("output_tokens"),
            cache_read: cached,
            cache_write: n("cache_write_input_tokens"),
        }
    }
}

/// Un lancement d'agent terminé.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    pub provider: Provider,
    pub role: RunRole,
    /// Nom de l'agent (« Manager », « t-4 »).
    pub agent: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// L'effort de réflexion demandé à ce lancement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::models::Effort>,
    pub started_at: u64,
    pub ended_at: u64,
    pub tokens: Tokens,
    /// Coût équivalent au prix public, en cents, quand la CLI le donne.
    #[serde(default)]
    pub cost_cents: Option<u64>,
    #[serde(default)]
    pub turns: Option<u32>,
    pub outcome: RunOutcome,
}

impl Run {
    pub fn task_id(&self) -> Option<TaskId> {
        self.task.as_deref().and_then(|t| t.parse().ok())
    }

    pub fn intent_id(&self) -> Option<IntentId> {
        self.intent.as_deref().and_then(|i| i.parse().ok())
    }

    /// Ce qu'il pèse sur la limite de son abonnement (jetons pondérés par le modèle).
    pub fn units(&self) -> u64 {
        crate::quota::run_units(self.provider, self.model.as_deref(), &self.tokens)
    }
}

/// L'état d'une fenêtre de limite d'abonnement, tel que la CLI l'a rapporté.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageLimit {
    pub provider: Provider,
    /// « seven_day », « five_hour »…
    pub window: String,
    /// Utilisation, en pour cent.
    pub percent: u8,
    /// Réinitialisation, en millisecondes Unix.
    #[serde(default)]
    pub resets_at: Option<u64>,
    /// « allowed », « allowed_warning », « rejected »…
    #[serde(default)]
    pub status: String,
    pub observed_at: u64,
}

impl UsageLimit {
    pub fn window_label(&self) -> &str {
        match self.window.as_str() {
            "seven_day" => "semaine",
            "five_hour" => "5 heures",
            "thirty_day" => "30 jours",
            "seven_day_opus" => "semaine · Opus",
            other => other,
        }
    }

    /// La limite est atteinte : les lancements échoueront.
    pub fn exhausted(&self) -> bool {
        self.status == "rejected" || self.percent >= 100
    }

    /// Toujours valable : sa fenêtre n'a pas été réinitialisée depuis.
    pub fn current(&self, now: u64) -> bool {
        self.resets_at.is_none_or(|r| r > now)
    }

    /// Identifie cette fenêtre jusqu'à sa réinitialisation (« claude:seven_day:1796371200 »).
    pub fn key(&self) -> String {
        format!("{}:{}:{}", self.provider.label().to_lowercase(), self.window, self.resets_at.unwrap_or(0) / 1000)
    }

    /// Même information qu'une observation précédente : inutile de la rejournaliser.
    pub fn same_as(&self, other: &UsageLimit) -> bool {
        (self.provider, &self.window, self.percent, self.resets_at, &self.status)
            == (other.provider, &other.window, other.percent, other.resets_at, &other.status)
    }

    /// Les fenêtres que rend l'app-server de Codex (`account/rateLimits/read`) :
    /// une principale et parfois une secondaire, en minutes.
    pub fn from_codex_read(result: &Value, now: u64) -> Vec<UsageLimit> {
        let limits = &result["rateLimits"];
        let reached = !limits["rateLimitReachedType"].is_null() || result["ordinaryUsageAllowed"] == Value::Bool(false);
        ["primary", "secondary"]
            .into_iter()
            .filter_map(|slot| {
                let w = &limits[slot];
                let percent = w["usedPercent"].as_i64()?.clamp(0, 100) as u8;
                let window = match w["windowDurationMins"].as_u64() {
                    Some(300) => "five_hour".to_owned(),
                    Some(10_080) => "seven_day".to_owned(),
                    Some(43_200) => "thirty_day".to_owned(),
                    Some(minutes) => format!("{minutes}_min"),
                    None => slot.to_owned(),
                };
                let status = if reached || percent >= 100 {
                    "rejected"
                } else if percent >= QUOTA_WARN_PERCENT {
                    "allowed_warning"
                } else {
                    "allowed"
                };
                Some(UsageLimit {
                    provider: Provider::Codex,
                    window,
                    percent,
                    resets_at: w["resetsAt"].as_u64().map(|s| s * 1000),
                    status: status.to_owned(),
                    observed_at: now,
                })
            })
            .collect()
    }

    /// Les fenêtres d'un `rate_limit_event` de Claude Code (abonnement).
    pub fn from_claude_event(event: &Value, now: u64) -> Vec<UsageLimit> {
        let info = &event["rate_limit_info"];
        let window = |name: &str, w: &Value| {
            let utilization = w["utilization"].as_f64()?;
            Some(UsageLimit {
                provider: Provider::Claude,
                window: name.to_owned(),
                percent: (utilization * 100.0).round().clamp(0.0, 100.0) as u8,
                resets_at: w["resetsAt"].as_u64().map(|s| s * 1000),
                status: w["status"].as_str().or(info["status"].as_str()).unwrap_or("").to_owned(),
                observed_at: now,
            })
        };
        match info["unifiedWindows"].as_object() {
            Some(windows) if !windows.is_empty() => windows.iter().filter_map(|(name, w)| window(name, w)).collect(),
            _ => info["rateLimitType"].as_str().and_then(|name| window(name, info)).into_iter().collect(),
        }
    }
}

/// Totaux d'une journée ou d'une tâche.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub runs: u32,
    pub tokens: Tokens,
    pub cost_cents: u64,
    pub claude_tokens: u64,
    pub codex_tokens: u64,
    /// Jetons pondérés par le modèle (voir `quota`) : ce qui pèse sur les limites.
    pub claude_units: u64,
    pub codex_units: u64,
}

impl Totals {
    fn add(&mut self, run: &Run) {
        self.runs += 1;
        self.tokens.add(&run.tokens);
        self.cost_cents += run.cost_cents.unwrap_or(0);
        let units = run.units();
        match run.provider {
            Provider::Claude => (self.claude_tokens += run.tokens.billable(), self.claude_units += units),
            Provider::Codex => (self.codex_tokens += run.tokens.billable(), self.codex_units += units),
        };
    }

    /// Les unités d'un fournisseur.
    pub fn units(&self, provider: Provider) -> u64 {
        match provider {
            Provider::Claude => self.claude_units,
            Provider::Codex => self.codex_units,
        }
    }

    pub fn merge(&mut self, other: &Totals) {
        self.runs += other.runs;
        self.tokens.add(&other.tokens);
        self.cost_cents += other.cost_cents;
        self.claude_tokens += other.claude_tokens;
        self.codex_tokens += other.codex_tokens;
        self.claude_units += other.claude_units;
        self.codex_units += other.codex_units;
    }
}

/// Le registre des coûts : agrégats bornés, construits en rejouant le journal.
#[derive(Clone, Debug, Default)]
pub struct Ledger {
    /// Décalage de l'heure locale sur UTC, en minutes : les journées sont
    /// celles de l'humain, pas celles de Greenwich.
    pub offset_minutes: i32,
    /// Par jour local (jours depuis l'epoch Unix).
    pub days: BTreeMap<i64, Totals>,
    pub tasks: BTreeMap<TaskId, Totals>,
    /// Par intention (manager, sessions et relectures), tant qu'elle est en
    /// mémoire ; archivée, ses totaux passent dans l'histoire du projet.
    pub intents: BTreeMap<IntentId, Totals>,
    pub recent: VecDeque<Run>,
    pub limits: BTreeMap<(Provider, String), UsageLimit>,
    pub total: Totals,
    /// Le lien entre unités consommées et points de limite, mesuré au fil des observations.
    pub calibration: Calibration,
}

impl Ledger {
    /// Un registre vide dont les journées suivent l'heure locale.
    pub fn local(offset_minutes: i32) -> Self {
        Self { offset_minutes, ..Self::default() }
    }

    /// Le jour local d'un instant.
    pub fn day(&self, ms: u64) -> i64 {
        local_day(ms, self.offset_minutes)
    }

    pub fn record(&mut self, run: &Run) {
        self.days.entry(self.day(run.ended_at)).or_default().add(run);
        if let Some(task) = run.task_id() {
            self.tasks.entry(task).or_default().add(run);
        }
        if let Some(intent) = run.intent_id() {
            self.intents.entry(intent).or_default().add(run);
        }
        self.total.add(run);
        self.recent.push_back(run.clone());
        while self.recent.len() > RECENT_RUNS {
            self.recent.pop_front();
        }
    }

    pub fn observe(&mut self, limit: &UsageLimit) {
        let key = (limit.provider, limit.window.clone());
        let newer = self.limits.get(&key).is_none_or(|l| l.observed_at <= limit.observed_at);
        if newer {
            self.calibration.observe(limit.provider, &limit.window, limit.percent, limit.resets_at, self.total.units(limit.provider));
            self.limits.insert(key, limit.clone());
        }
    }

    /// Totaux des `days` derniers jours, aujourd'hui compris.
    pub fn since(&self, now: u64, days: i64) -> Totals {
        let today = self.day(now);
        let mut totals = Totals::default();
        for (_, t) in self.days.range(today - (days - 1).max(0)..=today) {
            totals.merge(t);
        }
        totals
    }

    /// Les limites encore valables d'un fournisseur.
    pub fn current(&self, provider: Provider, now: u64) -> impl Iterator<Item = &UsageLimit> {
        self.limits.values().filter(move |l| l.provider == provider && l.current(now))
    }

    /// La limite d'abonnement la plus tendue d'un fournisseur, encore valable.
    pub fn tightest(&self, provider: Provider, now: u64) -> Option<&UsageLimit> {
        self.current(provider, now).max_by_key(|l| (l.exhausted(), l.percent))
    }

    pub fn limit(&self, provider: Provider, window: &str) -> Option<&UsageLimit> {
        self.limits.get(&(provider, window.to_owned()))
    }

    /// Ce que vaut un point de la limite de référence d'un fournisseur, mesuré ici.
    pub fn rate(&self, provider: Provider) -> Rate {
        self.calibration.rate(provider)
    }
}

/// « 1,2 M », « 340 k », « 812 ».
pub fn format_tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        // 999 500 et plus s'arrondissent au million, pas à « 1000 k ».
        1_000..=999_499 => format!("{} k", (n + 500) / 1000),
        _ => {
            let tenths = (n + 50_000) / 100_000;
            if tenths.is_multiple_of(10) { format!("{} M", tenths / 10) } else { format!("{},{} M", tenths / 10, tenths % 10) }
        }
    }
}

/// « 0,20 $ », « 12 $ ».
pub fn format_cents(cents: u64) -> String {
    if cents >= 10_000 {
        format!("{} $", (cents + 50) / 100)
    } else {
        format!("{},{:02} $", cents / 100, cents % 100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: u64 = 86_400_000;

    fn run(provider: Provider, task: Option<&str>, ended_at: u64, input: u64, output: u64, cost: Option<u64>) -> Run {
        Run {
            provider,
            role: if task.is_some() { RunRole::Session } else { RunRole::Manager },
            agent: "a".into(),
            task: task.map(Into::into),
            intent: None,
            model: None,
            effort: None,
            started_at: ended_at.saturating_sub(1000),
            ended_at,
            tokens: Tokens { input, output, cache_read: 10_000, cache_write: 0 },
            cost_cents: cost,
            turns: None,
            outcome: RunOutcome::Done,
        }
    }

    #[test]
    fn totals_by_day_task_and_window() {
        let mut ledger = Ledger::default();
        let day = 20_000 * DAY_MS;
        ledger.record(&run(Provider::Claude, Some("T-1"), day + 10, 100, 50, Some(20)));
        ledger.record(&run(Provider::Codex, None, day + 20, 1_000, 200, None));
        ledger.record(&run(Provider::Claude, Some("T-1"), day - DAY_MS, 300, 0, Some(5)));
        ledger.record(&run(Provider::Claude, Some("T-2"), day - 10 * DAY_MS, 7, 0, None));

        let today = ledger.since(day + 100, 1);
        assert_eq!((today.runs, today.cost_cents, today.claude_tokens, today.codex_tokens), (2, 20, 150, 1_200));
        assert_eq!(ledger.since(day + 100, 7).runs, 3);
        assert_eq!(ledger.since(day + 100, 30).runs, 4);
        assert_eq!(ledger.tasks[&TaskId(1)].cost_cents, 25);
        assert_eq!(ledger.total.tokens.cache_read, 40_000);
    }

    #[test]
    fn days_are_local() {
        // 23 h 30 UTC le 1er : déjà le 2 à Paris (UTC+1).
        let at = 20_000 * DAY_MS + 23 * 3_600_000 + 30 * 60_000;
        let mut paris = Ledger::local(60);
        paris.record(&run(Provider::Claude, None, at, 10, 0, None));
        assert_eq!(paris.days.keys().copied().collect::<Vec<_>>(), vec![20_001]);
        assert_eq!(paris.since(20_001 * DAY_MS + 12 * 3_600_000, 1).runs, 1);
        let mut utc = Ledger::default();
        utc.record(&run(Provider::Claude, None, at, 10, 0, None));
        assert_eq!(utc.days.keys().copied().collect::<Vec<_>>(), vec![20_000]);
    }

    #[test]
    fn only_the_latest_observation_counts() {
        let mut ledger = Ledger::default();
        let limit = |percent, at| UsageLimit {
            provider: Provider::Claude,
            window: "seven_day".into(),
            percent,
            resets_at: Some(5),
            status: "allowed_warning".into(),
            observed_at: at,
        };
        ledger.observe(&limit(94, 10));
        ledger.observe(&limit(95, 20));
        ledger.observe(&limit(90, 15));
        assert_eq!(ledger.limit(Provider::Claude, "seven_day").unwrap().percent, 95);
        assert_eq!(ledger.tightest(Provider::Claude, 0).unwrap().window_label(), "semaine");
        assert!(ledger.tightest(Provider::Claude, 5).is_none(), "réinitialisée");
        assert!(ledger.tightest(Provider::Codex, 0).is_none());
    }

    #[test]
    fn the_ledger_measures_what_a_point_of_the_week_is_worth() {
        let mut ledger = Ledger::default();
        let week = |percent, at| UsageLimit {
            provider: Provider::Claude,
            window: "seven_day".into(),
            percent,
            resets_at: Some(DAY_MS),
            status: "allowed".into(),
            observed_at: at,
        };
        ledger.observe(&week(9, 1));
        let mut opus = run(Provider::Claude, Some("T-1"), 2, 500_000, 0, None);
        opus.model = Some("claude-opus-5-5".into());
        opus.intent = Some("I-1".into());
        for _ in 0..3 {
            ledger.record(&opus);
        }
        ledger.observe(&week(12, 3));
        let rate = ledger.rate(Provider::Claude);
        assert!(rate.measured);
        assert_eq!(rate.units_per_percent, 1_000_000, "3 × 500 k jetons d'Opus pour 3 points");
        assert_eq!(ledger.intents[&IntentId(1)].claude_units, 3_000_000);
        assert_eq!(ledger.intents[&IntentId(1)].claude_tokens, 1_500_000);
        assert!(!ledger.rate(Provider::Codex).measured);
    }

    #[test]
    fn recent_runs_are_bounded() {
        let mut ledger = Ledger::default();
        for i in 0..(RECENT_RUNS as u64 + 50) {
            ledger.record(&run(Provider::Claude, None, i, 1, 1, None));
        }
        assert_eq!(ledger.recent.len(), RECENT_RUNS);
        assert_eq!(ledger.total.runs as usize, RECENT_RUNS + 50);
    }

    #[test]
    fn reads_what_the_clis_report() {
        // Extraits réels de Claude Code 2.1 et de codex exec 0.167.
        let event: Value = serde_json::from_str(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1796371200,"rateLimitType":"seven_day","utilization":0.95,"overageStatus":"rejected","isUsingOverage":false,"surpassedThreshold":0.75,"unifiedWindows":{"seven_day":{"utilization":0.95,"resetsAt":1796371200,"status":"allowed_warning","surpassedThreshold":0.75}}}}"#).unwrap();
        let limits = UsageLimit::from_claude_event(&event, 7);
        assert_eq!(limits.len(), 1);
        let week = &limits[0];
        assert_eq!((week.window.as_str(), week.percent, week.resets_at, week.status.as_str()), ("seven_day", 95, Some(1_796_371_200_000), "allowed_warning"));
        assert_eq!(week.key(), "claude:seven_day:1796371200");
        assert!(!week.exhausted() && week.current(1_796_371_199_999) && !week.current(1_796_371_200_000));

        let legacy: Value = serde_json::from_str(r#"{"rate_limit_info":{"status":"rejected","resetsAt":10,"rateLimitType":"five_hour","utilization":1.02}}"#).unwrap();
        let limits = UsageLimit::from_claude_event(&legacy, 7);
        assert_eq!((limits[0].window.as_str(), limits[0].percent, limits[0].exhausted()), ("five_hour", 100, true));

        // Réponse réelle de l'app-server de Codex 0.167 (offre « go » : une limite sur 30 jours).
        let read: Value = serde_json::from_str(r#"{"ordinaryUsageAllowed":true,"rateLimits":{"primary":{"usedPercent":6,"windowDurationMins":43200,"resetsAt":1798604354},"secondary":null,"planType":"go","limitId":"codex","rateLimitReachedType":null}}"#).unwrap();
        let codex = UsageLimit::from_codex_read(&read, 9);
        assert_eq!(codex.len(), 1);
        assert_eq!((codex[0].provider, codex[0].window_label(), codex[0].percent, codex[0].resets_at), (Provider::Codex, "30 jours", 6, Some(1_798_604_354_000)));
        assert!(!codex[0].exhausted());
        let plus: Value = serde_json::from_str(r#"{"rateLimits":{"primary":{"usedPercent":91,"windowDurationMins":300},"secondary":{"usedPercent":40,"windowDurationMins":10080},"rateLimitReachedType":"rate_limit_reached"}}"#).unwrap();
        let plus = UsageLimit::from_codex_read(&plus, 9);
        assert_eq!(plus.iter().map(|l| (l.window_label(), l.exhausted())).collect::<Vec<_>>(), vec![("5 heures", true), ("semaine", true)]);

        let claude: Value = serde_json::from_str(r#"{"input_tokens":16,"cache_creation_input_tokens":51286,"cache_read_input_tokens":294359,"output_tokens":2455}"#).unwrap();
        assert_eq!(Tokens::from_claude(&claude).billable(), 16 + 51_286 + 2_455);
        let codex: Value = serde_json::from_str(r#"{"input_tokens":83351,"cached_input_tokens":60160,"cache_write_input_tokens":0,"output_tokens":1488,"reasoning_output_tokens":1062}"#).unwrap();
        let codex = Tokens::from_codex(&codex);
        assert_eq!((codex.input, codex.cache_read, codex.billable()), (23_191, 60_160, 23_191 + 1_488));
    }

    #[test]
    fn formats() {
        assert_eq!(format_tokens(812), "812");
        assert_eq!(format_tokens(340_400), "340 k");
        assert_eq!(format_tokens(999_499), "999 k");
        assert_eq!(format_tokens(999_999), "1 M");
        assert_eq!(format_tokens(1_250_000), "1,3 M");
        assert_eq!(format_tokens(2_000_000), "2 M");
        assert_eq!(format_cents(20), "0,20 $");
        assert_eq!(format_cents(1_234), "12,34 $");
        assert_eq!(format_cents(31_200), "312 $");
    }
}
