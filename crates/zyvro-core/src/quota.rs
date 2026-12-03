//! Ce que consomme le travail, en part de la limite des abonnements :
//! « cette intention a pris 3 % de ta semaine Claude ».
//!
//! Les CLI donnent des jetons, les abonnements des pourcentages. Le lien se
//! mesure : entre deux observations d'une même fenêtre, la limite a monté de
//! tant de points pendant que les lancements d'Atlas Editor consommaient tant.
//! Tout ce qui tourne ailleurs sur le même abonnement (un autre projet, Claude
//! Code à la main) fait monter la limite sans être compté ici : la mesure est
//! alors prudente (elle surestime les pourcentages). Atlas Editor garde donc la
//! meilleure mesure vue, celle où il était le plus seul à consommer.
//!
//! L'unité est le jeton hors relectures de cache, pondéré par le modèle :
//! un jeton d'Opus pèse sur la limite comme deux de Sonnet.

use std::collections::BTreeMap;

use crate::cost::{Provider, Tokens};
use crate::models::ModelTier;

/// Montée minimale d'une limite, en points, avant de croire une mesure :
/// les pourcentages sont entiers, en dessous l'arrondi fausse tout.
pub const MIN_RISE: u8 = 3;
/// Deux observations dont la réinitialisation diffère de moins d'une heure
/// parlent de la même fenêtre (Codex la redonne à la seconde près).
const SAME_WINDOW_MS: u64 = 3_600_000;

/// Tant que rien n'est mesuré : unités par point de la semaine Claude.
/// Mesuré le 3 décembre 2026 sur un abonnement Max (1,1 à 1,2 M), arrondi vers le bas.
pub const DEFAULT_CLAUDE_PER_PERCENT: u64 = 1_000_000;
/// Tant que rien n'est mesuré : unités par point de la fenêtre de référence
/// de Codex. Mesuré sur le forfait « go » (30 jours) : 70 à 85 k.
pub const DEFAULT_CODEX_PER_PERCENT: u64 = 70_000;

/// Le poids d'un jeton d'un modèle, Sonnet valant 1 (les rapports donnés au manager).
pub fn weight(provider: Provider, model: Option<&str>) -> f64 {
    match provider {
        Provider::Codex => 1.0,
        Provider::Claude => model.and_then(ModelTier::from_name).map_or(1.0, ModelTier::weight),
    }
}

/// Les unités de consommation de `tokens` jetons facturables.
pub fn units(provider: Provider, model: Option<&str>, billable: u64) -> u64 {
    (billable as f64 * weight(provider, model)).round() as u64
}

/// Les unités d'un lancement.
pub fn run_units(provider: Provider, model: Option<&str>, tokens: &Tokens) -> u64 {
    units(provider, model, tokens.billable())
}

/// La fenêtre qui sert de référence à un fournisseur, parmi celles qu'il
/// rapporte : la semaine, sinon les 30 jours (forfaits sans limite hebdomadaire).
pub fn reference_windows(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude => &["seven_day"],
        Provider::Codex => &["seven_day", "thirty_day"],
    }
}

/// Où en était une fenêtre quand Atlas Editor a commencé à la mesurer.
#[derive(Clone, Debug, PartialEq)]
struct Anchor {
    resets_at: Option<u64>,
    percent: u8,
    /// Unités consommées (cumul du fournisseur) à ce moment.
    units: u64,
    /// La dernière mesure de cette fenêtre, si la limite a assez monté.
    rate: Option<u64>,
}

/// Unités par point de limite, mesurées fenêtre par fenêtre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calibration {
    anchors: BTreeMap<(Provider, String), Anchor>,
    /// La meilleure mesure des fenêtres terminées.
    best: BTreeMap<(Provider, String), u64>,
}

impl Calibration {
    /// Une observation de limite, avec le cumul des unités du fournisseur à cet instant.
    pub fn observe(&mut self, provider: Provider, window: &str, percent: u8, resets_at: Option<u64>, units: u64) {
        if !reference_windows(provider).contains(&window) {
            return;
        }
        let key = (provider, window.to_owned());
        let same = |a: &Anchor| match (a.resets_at, resets_at) {
            (Some(x), Some(y)) => x.abs_diff(y) < SAME_WINDOW_MS,
            (x, y) => x == y,
        };
        match self.anchors.get_mut(&key) {
            Some(a) if same(a) && percent >= a.percent => {
                let rise = percent - a.percent;
                if rise >= MIN_RISE {
                    a.rate = Some(units.saturating_sub(a.units) / u64::from(rise));
                }
            }
            _ => {
                if let Some(old) = self.anchors.get(&key).and_then(|a| a.rate) {
                    let best = self.best.entry(key.clone()).or_default();
                    *best = (*best).max(old);
                }
                self.anchors.insert(key, Anchor { resets_at, percent, units, rate: None });
            }
        }
    }

    /// Unités par point de la fenêtre `window`, si elles ont été mesurées.
    pub fn measured(&self, provider: Provider, window: &str) -> Option<u64> {
        let key = (provider, window.to_owned());
        let current = self.anchors.get(&key).and_then(|a| a.rate);
        current.into_iter().chain(self.best.get(&key).copied()).filter(|r| *r > 0).max()
    }

    /// La fenêtre de référence d'un fournisseur et sa mesure : la première
    /// fenêtre observée parmi les références, sinon la première par défaut.
    pub fn rate(&self, provider: Provider) -> Rate {
        let windows = reference_windows(provider);
        let seen = windows.iter().find(|w| self.anchors.contains_key(&(provider, (**w).to_owned())));
        let window = seen.copied().unwrap_or(windows[0]);
        match self.measured(provider, window) {
            Some(units_per_percent) => Rate { provider, window, units_per_percent, measured: true },
            None => Rate::default_for(provider, window),
        }
    }
}

/// Combien d'unités vaut un point de la limite de référence d'un fournisseur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub provider: Provider,
    /// « seven_day » ou « thirty_day ».
    pub window: &'static str,
    pub units_per_percent: u64,
    /// Mesurée sur ce projet ou un autre ; sinon une valeur par défaut.
    pub measured: bool,
}

impl Rate {
    pub fn default_for(provider: Provider, window: &'static str) -> Self {
        let units_per_percent = match provider {
            Provider::Claude => DEFAULT_CLAUDE_PER_PERCENT,
            Provider::Codex => DEFAULT_CODEX_PER_PERCENT,
        };
        Rate { provider, window, units_per_percent, measured: false }
    }

    /// La meilleure de deux mesures d'une même fenêtre (la plus généreuse :
    /// la moins faussée par ce qui consommait ailleurs).
    pub fn best(self, other: Rate) -> Rate {
        match (self.measured, other.measured) {
            (true, true) if self.window == other.window => if other.units_per_percent > self.units_per_percent { other } else { self },
            (false, true) if self.window == other.window => other,
            _ => self,
        }
    }

    /// La part de la fenêtre que représentent `units`, en pour cent.
    pub fn percent(&self, units: u64) -> f64 {
        units as f64 / self.units_per_percent.max(1) as f64
    }

    /// « semaine », « 30 jours ».
    pub fn window_label(&self) -> &'static str {
        match self.window {
            "seven_day" => "semaine",
            "thirty_day" => "30 jours",
            other => other,
        }
    }
}

/// « 3 % », « 0,4 % », « < 0,1 % ».
pub fn format_percent(p: f64) -> String {
    if p <= 0.0 {
        "0 %".to_owned()
    } else if p < 0.1 {
        "< 0,1 %".to_owned()
    } else if p < 10.0 {
        let tenths = (p * 10.0).round() as u64;
        if tenths.is_multiple_of(10) { format!("{} %", tenths / 10) } else { format!("{},{} %", tenths / 10, tenths % 10) }
    } else {
        format!("{} %", p.round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_weigh_on_the_limit() {
        assert_eq!(units(Provider::Claude, Some("claude-opus-5-5"), 1_000), 2_000);
        assert_eq!(units(Provider::Claude, Some("sonnet"), 1_000), 1_000);
        assert_eq!(units(Provider::Claude, None, 1_000), 1_000);
        assert_eq!(units(Provider::Claude, Some("haiku"), 1_000), 50);
        assert_eq!(units(Provider::Codex, Some("gpt-6"), 1_000), 1_000);
    }

    #[test]
    fn a_rise_of_the_week_is_measured() {
        let mut c = Calibration::default();
        assert!(!c.rate(Provider::Claude).measured);
        c.observe(Provider::Claude, "seven_day", 9, Some(5_000_000), 100);
        c.observe(Provider::Claude, "seven_day", 11, Some(5_000_000), 2_000_100);
        assert!(!c.rate(Provider::Claude).measured, "deux points : l'arrondi fausse trop");
        c.observe(Provider::Claude, "seven_day", 12, Some(5_000_000), 3_000_100);
        let rate = c.rate(Provider::Claude);
        assert_eq!((rate.measured, rate.units_per_percent, rate.window_label()), (true, 1_000_000, "semaine"));
        assert_eq!(rate.percent(2_500_000), 2.5);
        c.observe(Provider::Claude, "five_hour", 50, Some(1), 9_000_000);
        assert_eq!(c.rate(Provider::Claude).units_per_percent, 1_000_000, "seule la semaine sert");
    }

    #[test]
    fn a_new_window_starts_over_and_keeps_the_best() {
        let mut c = Calibration::default();
        c.observe(Provider::Claude, "seven_day", 10, Some(5_000_000), 0);
        c.observe(Provider::Claude, "seven_day", 14, Some(5_000_000), 4_800_000);
        // Réinitialisée : une nouvelle fenêtre, consommée surtout ailleurs.
        c.observe(Provider::Claude, "seven_day", 1, Some(9_000_000_000), 4_800_000);
        assert_eq!(c.rate(Provider::Claude).units_per_percent, 1_200_000);
        c.observe(Provider::Claude, "seven_day", 6, Some(9_000_000_000), 5_300_000);
        assert_eq!(c.rate(Provider::Claude).units_per_percent, 1_200_000, "100 k par point : un autre projet consommait");
        // La même réinitialisation, redonnée une seconde plus tard.
        c.observe(Provider::Claude, "seven_day", 7, Some(9_000_001_000), 5_400_000);
        assert_eq!(c.anchors[&(Provider::Claude, "seven_day".to_owned())].percent, 1);
    }

    #[test]
    fn codex_without_a_week_uses_its_thirty_days() {
        let mut c = Calibration::default();
        assert_eq!(c.rate(Provider::Codex).window, "seven_day");
        c.observe(Provider::Codex, "thirty_day", 31, Some(7), 0);
        c.observe(Provider::Codex, "thirty_day", 52, Some(7), 1_507_632);
        let rate = c.rate(Provider::Codex);
        assert_eq!((rate.window, rate.units_per_percent, rate.measured), ("thirty_day", 71_792, true));
        let other = Rate { units_per_percent: 85_000, ..rate };
        assert_eq!(rate.best(other).units_per_percent, 85_000);
        assert_eq!(Rate::default_for(Provider::Codex, "thirty_day").best(rate), rate);
    }

    #[test]
    fn percents_read_well() {
        assert_eq!(format_percent(0.0), "0 %");
        assert_eq!(format_percent(0.04), "< 0,1 %");
        assert_eq!(format_percent(0.42), "0,4 %");
        assert_eq!(format_percent(3.0), "3 %");
        assert_eq!(format_percent(12.4), "12 %");
    }
}
