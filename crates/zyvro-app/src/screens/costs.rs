//! Coûts : ce que les agents consomment, et ce que les abonnements disent de
//! leurs limites. « Un compteur de vitesse » : des chiffres sobres, des jauges
//! grises qui ne prennent la couleur qu'au-delà d'un seuil. Rien n'est estimé :
//! tout vient de ce que les CLI ont rapporté, lancement par lancement.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, SharedString, div, relative};
use zyvro_core::cost::{
    Ledger, Provider, QUOTA_ASK_PERCENT, QUOTA_WARN_PERCENT, Run, RunOutcome, RunRole, Totals, UsageLimit, format_cents, format_tokens,
};
use zyvro_core::decision::DecisionKind;
use zyvro_core::text::{format_day, format_duration};
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::{local_offset_minutes, now_ms};

use super::{empty_state, level_tone, limit_meter, mono, section_title, warn_mark};
use crate::theme::{self, Identity, Tone, leading, radius, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Jours montrés dans l'histogramme.
const DAYS_SHOWN: i64 = 14;
/// Hauteur de la zone des barres (px à 100 %).
const CHART_HEIGHT: f32 = 120.;
/// Lignes de grille horizontales au-dessus de la ligne de base.
const GRID_LINES: u64 = 3;
const RECENT_SHOWN: usize = 25;
const TASKS_SHOWN: usize = 12;

/// Une couleur par fournisseur, la même sur tous les écrans.
const CLAUDE: Identity = Identity::Claude;
const CODEX: Identity = Identity::Gpt;

/// Colonnes des tableaux (px à 100 %) ; la colonne de texte prend le reste.
const COL_ID: f32 = 64.;
const COL_WHEN: f32 = 96.;
const COL_RUNS: f32 = 96.;
const COL_TOKENS: f32 = 96.;
const COL_BUDGET: f32 = 200.;
const COL_COST: f32 = 72.;
const COL_TIME: f32 = 72.;
const COL_OUTCOME: f32 = 88.;
/// Cartes de limite : passent à la ligne sous 280, ne s'étirent pas au-delà de 440.
const LIMIT_MIN_W: f32 = 280.;
const LIMIT_MAX_W: f32 = 440.;
/// Chiffre clé : quatre par ligne sur un écran large, deux au zoom.
const KPI_MIN_W: f32 = 200.;
/// L'échelle à gauche du graphique (« 250 k »).
const SCALE_W: f32 = 44.;
/// Une barre ne s'élargit pas au-delà, même sur un écran large.
const BAR_MAX_W: f32 = 28.;
/// Une valeur non nulle reste visible, si petite soit-elle.
const BAR_MIN_H: f32 = 2.;
/// Filet d'une ligne de grille.
const HAIRLINE: f32 = 1.;

struct TaskRow {
    id: String,
    title: String,
    totals: Totals,
    budget: Option<(u8, String)>,
}

impl Workspace {
    pub(crate) fn render_costs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let codex_status = self.agents.codex_limits_status();
        let now = now_ms();
        let offset = local_offset_minutes();
        let (ledger, tasks, answers) = self.engine.read(|s| {
            // Ce que l'humain a répondu à la question de quota, par fenêtre de limite.
            let answers: HashMap<String, bool> = s
                .decisions
                .values()
                .filter(|d| d.kind == DecisionKind::Quota && d.requested_by == Actor::System)
                .filter_map(|d| {
                    let r = d.resolution.as_ref().filter(|r| r.by == Actor::Human)?;
                    let (verb, key) = r.answer.split_once('/')?;
                    Some((key.to_owned(), verb == "go"))
                })
                .collect();
            let mut tasks: Vec<TaskRow> = s
                .costs
                .tasks
                .iter()
                .map(|(id, totals)| {
                    let task = s.tasks.get(id);
                    TaskRow {
                        id: id.to_string(),
                        title: task.map_or_else(String::new, |t| t.title.clone()),
                        totals: *totals,
                        budget: task.map(|t| (t.budget_percent().min(100) as u8, t.budget_label())),
                    }
                })
                .collect();
            tasks.sort_by_key(|t| std::cmp::Reverse(t.totals.tokens.billable()));
            tasks.truncate(TASKS_SHOWN);
            (s.costs.clone(), tasks, answers)
        });
        if ledger.total.runs == 0 && ledger.limits.is_empty() {
            return empty_state(
                IconName::Gauge,
                None,
                "Aucun lancement mesuré pour l’instant",
                "Chaque lancement d’agent sera compté ici : jetons, coût équivalent au prix de l’API, et limites des abonnements telles que les CLI les rapportent.",
            )
            .into_any_element();
        }

        div()
            .flex()
            .flex_col()
            .gap(u(sp::S10))
            .child(limits_section(&ledger, &answers, codex_status, now, offset, cx))
            .child(totals_section(&ledger, now))
            .child(days_section(&ledger, now))
            .when(!tasks.is_empty(), |d| d.child(tasks_section(tasks)))
            .when(!ledger.recent.is_empty(), |d| d.child(runs_section(&ledger, now)))
            .into_any_element()
    }
}

fn section(title: &str, hint: Option<&str>) -> Div {
    div().flex().flex_col().gap(u(sp::S5)).child(
        div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(u(sp::S6))
            .gap_y(u(sp::S1))
            .child(section_title(title, None))
            .when_some(hint, |d, h| d.child(ui::meta(h.to_owned()))),
    )
}

/// Un chiffre en chasse fixe.
fn figure(t: impl Into<SharedString>) -> Div {
    div().font_features(theme::tabular()).whitespace_nowrap().child(t.into())
}

/// Une cellule de tableau : largeur fixe, ou le reste (`None`). `end` : aligné à droite.
fn cell(width: Option<f32>, end: bool) -> Div {
    let d = div().flex().items_center().min_w_0().when(end, |d| d.justify_end());
    match width {
        Some(w) => d.flex_none().w(u(w)),
        None => d.flex_1(),
    }
}

// ------------------------------------------------------------ limites

fn limits_section(
    ledger: &Ledger,
    answers: &HashMap<String, bool>,
    (reading, error, read_at): (bool, Option<String>, Option<u64>),
    now: u64,
    offset: i32,
    cx: &mut Context<Workspace>,
) -> Div {
    let claude: Vec<&UsageLimit> = ledger.current(Provider::Claude, now).collect();
    let codex: Vec<&UsageLimit> = ledger.current(Provider::Codex, now).collect();
    let refresh = if reading {
        ui::button_busy("codex-refresh", "Lecture…", ButtonKind::Secondary, true)
    } else {
        ui::button_icon("codex-refresh", IconName::Refresh, "Actualiser", ButtonKind::Secondary, true)
            .tooltip(ui::tooltip("Relire les limites de Codex maintenant"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.agents.refresh_codex_limits();
                cx.notify();
            }))
    };
    // L'erreur de lecture ne se dit qu'une fois : dans la carte de Codex
    // s'il n'a encore rien rapporté, sinon sous les cartes.
    let error_below = error.clone().filter(|_| !reading && !codex.is_empty());
    section("Limites des abonnements", Some("Claude les rapporte à chaque session ; Codex à chaque lancement, ou à la demande."))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(u(sp::S6))
                .when(claude.is_empty(), |d| {
                    d.child(limit_placeholder("Claude · sessions", "Pas encore observée : Claude Code rapporte ses limites au lancement d’une session."))
                })
                .children(claude.into_iter().map(|l| limit_card(l, answers.get(&l.key()).copied(), l.observed_at, now, offset)))
                .when(codex.is_empty(), |d| {
                    let text = match (&error, reading) {
                        (_, true) => "Lecture auprès de Codex…".to_owned(),
                        (Some(e), false) => format!("Lecture impossible : {e}"),
                        (None, false) => "Pas encore lue : Zyvro la lit au démarrage et après chaque lancement de Codex.".to_owned(),
                    };
                    d.child(limit_placeholder("Codex · manager et relecture", &text))
                })
                .children(codex.into_iter().map(|l| {
                    let seen = read_at.map_or(l.observed_at, |r| r.max(l.observed_at));
                    limit_card(l, answers.get(&l.key()).copied(), seen, now, offset)
                })),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S5))
                .child(refresh)
                .when_some(error_below, |d, e| {
                    d.child(div().text_size(u(text::XS)).text_color(Tone::Danger.text()).child(format!("Dernière lecture de Codex impossible : {e}")))
                }),
        )
}

fn limit_shell() -> Div {
    ui::card().flex().flex_col().gap(u(sp::S4)).flex_1().min_w(u(LIMIT_MIN_W)).max_w(u(LIMIT_MAX_W)).p(u(sp::S7))
}

fn limit_placeholder(title: &str, body: &str) -> Div {
    limit_shell()
        .child(ui::meter_head(title.to_owned(), "—", None))
        .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).line_height(relative(leading::NORMAL)).child(body.to_owned()))
}

/// `accepted` : la réponse de l'humain pour cette fenêtre (continuer ou attendre).
/// `seen` : la dernière fois que cette limite a été lue (même inchangée).
fn limit_card(limit: &UsageLimit, accepted: Option<bool>, seen: u64, now: u64, offset: i32) -> Div {
    let tone = if limit.exhausted() { Some(Tone::Danger) } else { level_tone(limit.percent) };
    let status = match limit.status.as_str() {
        "rejected" => Some(("Atteinte", Tone::Danger)),
        "allowed_warning" => Some(("Avertissement", Tone::Drift)),
        _ => None,
    };
    let claude = limit.provider == Provider::Claude;
    let consequence = if limit.exhausted() {
        Some(if claude {
            "Zyvro ne lance plus de session avant la réinitialisation.".to_owned()
        } else {
            "Plus de manager ni de relecture avant la réinitialisation ; tu relis seul.".to_owned()
        })
    } else if limit.percent >= QUOTA_ASK_PERCENT {
        Some(match (accepted, claude) {
            (Some(true), true) => "Tu as choisi de continuer : les sessions partent jusqu’à la limite.".to_owned(),
            (Some(false), true) => "Tu as choisi d’attendre : aucune session avant la réinitialisation.".to_owned(),
            (None, true) => format!("Au-delà de {QUOTA_ASK_PERCENT} %, Zyvro te demande avant de lancer une session."),
            (Some(true), false) => "Tu as choisi de continuer : manager et relecture travaillent jusqu’à la limite.".to_owned(),
            (Some(false), false) => "Tu as choisi d’attendre : ni manager ni relecture avant la réinitialisation.".to_owned(),
            (None, false) => format!("Au-delà de {QUOTA_ASK_PERCENT} %, Zyvro te demande avant de lancer le manager ou la relecture."),
        })
    } else if limit.percent >= QUOTA_WARN_PERCENT && claude {
        Some("Le manager en est informé : il découpe plus court.".to_owned())
    } else {
        None
    };
    limit_shell()
        .child(limit_meter(limit, now, Some(offset)))
        .when_some(consequence, |d, c| {
            d.child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(tone.map_or(theme::text_secondary(), Tone::text)).child(c))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(u(sp::S4))
                .child(ui::meta(format!("Lue {}", ui::ago(seen, now))))
                .when_some(status, |d, (label, t)| d.child(ui::pill(label, Some(t), true))),
        )
}

// ------------------------------------------------------------ totaux

fn totals_section(ledger: &Ledger, now: u64) -> Div {
    section("Consommation", Some("Jetons hors relectures de cache ; coût au prix public de l’API, même sur abonnement.")).child(
        div()
            .flex()
            .flex_wrap()
            .gap(u(sp::S6))
            .child(kpi("Aujourd’hui", ledger.since(now, 1)))
            .child(kpi("7 jours", ledger.since(now, 7)))
            .child(kpi("30 jours", ledger.since(now, 30)))
            .child(kpi("Depuis le début", ledger.total)),
    )
}

fn kpi(label: &str, t: Totals) -> Div {
    let runs = match t.runs {
        0 => "Aucun lancement".to_owned(),
        n => ui::capitalize(&ui::plural(n as usize, "lancement")),
    };
    ui::stat_tile(
        label.to_owned(),
        format!("{} jetons", format_tokens(t.tokens.billable())),
        Some(format!("Claude {} · Codex {}", format_tokens(t.claude_tokens), format_tokens(t.codex_tokens)).into()),
        None,
    )
    .min_w(u(KPI_MIN_W))
    .child(ui::meta(format!("{runs} · {} éq. API", format_cents(t.cost_cents))).font_features(theme::tabular()))
    .child(ui::meta(format!("Cache relu : {} jetons", format_tokens(t.tokens.cache_read))).font_features(theme::tabular()))
}

// ------------------------------------------------------------ par jour

/// Un pas « rond » (1, 2, 2,5 ou 5 fois une puissance de dix) au moins égal à `x`.
fn nice_step(x: u64) -> u64 {
    let x = x.max(1);
    let mut p = 1u64;
    while p.saturating_mul(10) <= x {
        p *= 10;
    }
    [p, 2 * p, 5 * p / 2, 5 * p, 10 * p].into_iter().filter(|&c| c >= x).min().unwrap_or(10 * p)
}

fn days_section(ledger: &Ledger, now: u64) -> Div {
    let today = ledger.day(now);
    let days: Vec<(i64, Totals)> =
        (today - DAYS_SHOWN + 1..=today).map(|d| (d, ledger.days.get(&d).copied().unwrap_or_default())).collect();
    let max = days.iter().map(|(_, t)| t.claude_tokens + t.codex_tokens).max().unwrap_or(0);
    let step = nice_step(max.div_ceil(GRID_LINES));
    let top = step * GRID_LINES;
    let shown = days.len();
    let frac = |k: u64| k as f32 / GRID_LINES as f32;

    // L'échelle à gauche : une valeur par ligne de grille, posée juste au-dessus.
    let scale = div()
        .relative()
        .flex_none()
        .w(u(SCALE_W))
        .h(u(CHART_HEIGHT))
        .text_size(u(text::XXS))
        .line_height(relative(1.))
        .font_features(theme::tabular())
        .text_color(theme::text_tertiary())
        .children((0..=GRID_LINES).map(|k| {
            div().absolute().right_0().bottom(relative(frac(k))).pb(u(sp::S1)).whitespace_nowrap().child(if k == 0 { "0".to_owned() } else { format_tokens(step * k) })
        }));
    let bars = div()
        .relative()
        .h(u(CHART_HEIGHT))
        .border_b_1()
        .border_color(theme::border_strong())
        .children((1..=GRID_LINES).map(|k| div().absolute().left_0().right_0().bottom(relative(frac(k))).h(u(HAIRLINE)).bg(theme::border_subtle())))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_end()
                .gap(u(sp::S3))
                .children(days.iter().map(|&(day, t)| day_column(day, t, top, day == today))),
        );
    let labels = div().flex().gap(u(sp::S3)).children(days.iter().enumerate().map(|(i, &(day, _))| {
        let is_today = day == today;
        // Un jour sur deux, aujourd'hui toujours : les dates ne se chevauchent pas.
        let label = (is_today || (shown - 1 - i).is_multiple_of(2)).then(|| if is_today { "Auj.".to_owned() } else { format_day(day) });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .justify_center()
            .whitespace_nowrap()
            .text_size(u(text::XXS))
            .text_color(if is_today { theme::text_primary() } else { theme::text_tertiary() })
            .when(is_today, |d| d.font_weight(FontWeight::SEMIBOLD))
            .children(label)
    }));
    section("Par jour", Some("Les 14 derniers jours ; survole une barre pour le détail.")).child(
        ui::card()
            .flex()
            .flex_col()
            .gap(u(sp::S6))
            .p(u(sp::S7))
            // La graduation du haut est posée au-dessus de sa ligne : la légende lui laisse la place.
            .child(div().flex().gap(u(sp::S7)).pb(u(sp::S4)).child(legend("Claude", CLAUDE)).child(legend("Codex", CODEX)))
            .child(
                div()
                    .flex()
                    .gap(u(sp::S4))
                    .child(scale)
                    .child(div().flex().flex_col().gap(u(sp::S3)).flex_1().min_w_0().child(bars).child(labels)),
            ),
    )
}

/// Même forme que les titres de fournisseur : la pastille de son identité.
fn legend(label: &str, who: Identity) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .text_size(u(text::XS))
        .text_color(theme::text_secondary())
        .child(ui::identity_swatch(who))
        .child(label.to_owned())
}

/// Une colonne du graphique : Codex au-dessus de Claude, arrondie en haut
/// seulement ; les chiffres sont dans l'infobulle.
fn day_column(day: i64, t: Totals, top: u64, today: bool) -> impl IntoElement {
    let total = t.claude_tokens + t.codex_tokens;
    let h = |n: u64| relative(n as f32 / top.max(1) as f32);
    let tip = if total == 0 {
        format!("{} · aucun jeton", format_day(day))
    } else {
        format!("{} · Claude {} · Codex {} jetons", format_day(day), format_tokens(t.claude_tokens), format_tokens(t.codex_tokens))
    };
    let segment = |n: u64, who: Identity, rounded: bool| {
        div().flex_none().w_full().max_w(u(BAR_MAX_W)).h(h(n)).min_h(u(BAR_MIN_H)).bg(who.fg()).when(rounded, |d| d.rounded_t(u(radius::XS)))
    };
    div()
        .id(ElementId::Name(format!("cost-day-{day}").into()))
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .flex_1()
        .min_w_0()
        .h_full()
        .rounded_t(u(radius::XS))
        .when(today, |d| d.bg(theme::bg_hover()))
        .hover(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(tip))
        .when(t.codex_tokens > 0, |d| d.child(segment(t.codex_tokens, CODEX, true)))
        .when(t.claude_tokens > 0, |d| d.child(segment(t.claude_tokens, CLAUDE, t.codex_tokens == 0)))
}

// ------------------------------------------------------------ par tâche

fn tasks_section(tasks: Vec<TaskRow>) -> Div {
    let count = tasks.len();
    let header = ui::table_header([
        cell(Some(COL_ID), false).child("Tâche"),
        cell(None, false).child("Titre"),
        cell(Some(COL_RUNS), true).child("Lancements"),
        cell(Some(COL_TOKENS), true).child("Jetons"),
        cell(Some(COL_BUDGET), false).child("Budget"),
        cell(Some(COL_COST), true).child("Éq. API"),
    ]);
    section("Par tâche", Some("Les plus coûteuses d’abord.")).child(ui::card().overflow_hidden().child(header).children(
        tasks.into_iter().enumerate().map(|(i, t)| {
            let (percent, label) = t.budget.unwrap_or((0, String::new()));
            ui::row()
                .when(i + 1 == count, |d| d.border_color(theme::transparent()))
                .text_size(u(text::SM))
                .child(cell(Some(COL_ID), false).child(mono(t.id)))
                .child(cell(None, false).child(div().truncate().child(t.title)))
                .child(cell(Some(COL_RUNS), true).text_color(theme::text_secondary()).child(figure(t.totals.runs.to_string())))
                .child(cell(Some(COL_TOKENS), true).font_weight(FontWeight::MEDIUM).child(figure(format_tokens(t.totals.tokens.billable()))))
                .child(
                    cell(Some(COL_BUDGET), false)
                        .gap(u(sp::S4))
                        .child(ui::meter(percent, level_tone(percent), 64., warn_mark()))
                        .child(div().min_w_0().truncate().child(ui::meta(label))),
                )
                .child(cell(Some(COL_COST), true).text_color(theme::text_secondary()).child(figure(format_cents(t.totals.cost_cents))))
        }),
    ))
}

// ------------------------------------------------------------ lancements

fn runs_section(ledger: &Ledger, now: u64) -> Div {
    let runs: Vec<&Run> = ledger.recent.iter().rev().take(RECENT_SHOWN).collect();
    let count = runs.len();
    let header = ui::table_header([
        cell(Some(COL_WHEN), false).child("Quand"),
        cell(None, false).child("Agent"),
        cell(Some(COL_ID), false).child("Cible"),
        cell(Some(COL_TIME), true).child("Durée"),
        cell(Some(COL_TOKENS), true).child("Jetons"),
        cell(Some(COL_COST), true).child("Éq. API"),
        cell(Some(COL_OUTCOME), true).child("Issue"),
    ]);
    section("Derniers lancements", None).child(
        ui::card()
            .overflow_hidden()
            .child(header)
            .children(runs.into_iter().enumerate().map(|(i, r)| run_row(i, r, i + 1 == count, now))),
    )
}

fn run_row(i: usize, r: &Run, last: bool, now: u64) -> Div {
    let (who, what) = match (r.provider, r.role) {
        (Provider::Codex, RunRole::Reviewer) => (CODEX, "Codex · relecture"),
        (Provider::Codex, _) => (CODEX, "Codex"),
        (Provider::Claude, RunRole::Session) => (CLAUDE, "Claude Code"),
        (Provider::Claude, _) => (CLAUDE, "Claude"),
    };
    let outcome = match r.outcome {
        RunOutcome::Done => ui::pill("Terminé", Some(Tone::Success), true),
        RunOutcome::Failed => ui::pill("Échec", Some(Tone::Danger), true),
        RunOutcome::Stopped => ui::pill("Arrêté", None, true),
    };
    let target = r.task.clone().or_else(|| r.intent.clone()).unwrap_or_default();
    ui::row()
        .when(last, |d| d.border_color(theme::transparent()))
        .text_size(u(text::SM))
        .child(cell(Some(COL_WHEN), false).child(ui::meta(ui::ago(r.ended_at, now)).whitespace_nowrap()))
        .child(
            cell(None, false)
                .gap(u(sp::S4))
                .child(ui::identity_swatch(who))
                .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(r.agent.clone()))
                .child(div().min_w_0().truncate().child(ui::meta(r.model.clone().unwrap_or_else(|| what.to_owned())))),
        )
        .child(cell(Some(COL_ID), false).child(mono(target)))
        .child(cell(Some(COL_TIME), true).text_color(theme::text_secondary()).child(figure(format_duration(r.ended_at.saturating_sub(r.started_at)))))
        .child(
            cell(Some(COL_TOKENS), true).child(
                div()
                    .id(ElementId::Name(format!("run-tokens-{i}").into()))
                    .font_weight(FontWeight::MEDIUM)
                    .font_features(theme::tabular())
                    .whitespace_nowrap()
                    .tooltip(ui::tooltip(format!("Cache relu : {} jetons", format_tokens(r.tokens.cache_read))))
                    .child(format_tokens(r.tokens.billable())),
            ),
        )
        .child(cell(Some(COL_COST), true).text_color(theme::text_secondary()).child(figure(r.cost_cents.map_or_else(|| "—".to_owned(), format_cents))))
        .child(cell(Some(COL_OUTCOME), true).child(outcome))
}

#[cfg(test)]
mod tests {
    use super::nice_step;

    #[test]
    fn la_grille_tombe_sur_des_valeurs_rondes() {
        assert_eq!(nice_step(0), 1);
        assert_eq!(nice_step(3), 5);
        assert_eq!(nice_step(2_100), 2_500);
        assert_eq!(nice_step(240_000), 250_000);
        assert_eq!(nice_step(600_001), 1_000_000);
        assert_eq!(nice_step(1_000), 1_000);
    }
}
