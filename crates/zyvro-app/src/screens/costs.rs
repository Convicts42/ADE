//! Coûts : ce que les agents consomment, et ce que les abonnements disent de
//! leurs limites. « Un compteur de vitesse » : de grands chiffres sobres, des
//! jauges aux couleurs des fournisseurs qui ne virent à l'orange qu'au-delà
//! d'un seuil. Rien n'est estimé : tout vient de ce que les CLI ont rapporté,
//! lancement par lancement.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, FontWeight, SharedString, div, relative};
use zyvro_core::cost::{
    Ledger, Provider, QUOTA_ASK_PERCENT, QUOTA_WARN_PERCENT, Run, RunOutcome, RunRole, Totals, UsageLimit, format_cents, format_tokens,
};
use zyvro_core::decision::DecisionKind;
use zyvro_core::text::{format_day, format_duration, format_moment};
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::{local_offset_minutes, now_ms};

use super::{Page, big_figure, empty_page, figures, gauge, level_tone, provider_ink, section, warn_mark};
use crate::theme::{self, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Jours montrés dans l'histogramme.
const DAYS_SHOWN: i64 = 14;
/// Hauteur de la zone des barres (px à 100 %).
const CHART_HEIGHT: f32 = 168.;
/// Lignes de grille horizontales au-dessus de la ligne de base.
const GRID_LINES: u64 = 3;
const RECENT_SHOWN: usize = 25;
const TASKS_SHOWN: usize = 12;

/// Colonnes des tableaux (px à 100 %) ; la colonne de texte prend le reste.
const COL_ID: f32 = 72.;
const COL_WHEN: f32 = 104.;
const COL_RUNS: f32 = 96.;
const COL_TOKENS: f32 = 96.;
const COL_BUDGET: f32 = 200.;
const COL_COST: f32 = 80.;
const COL_TIME: f32 = 80.;
const COL_OUTCOME: f32 = 96.;
/// Cartes de limite : passent à la ligne sous 300.
const LIMIT_MIN_W: f32 = 300.;
/// L'échelle à gauche du graphique (« 250 k »).
const SCALE_W: f32 = 44.;
/// Une barre ne s'élargit pas au-delà, même sur un écran large.
const BAR_MAX_W: f32 = 30.;
/// Une valeur non nulle reste visible, si petite soit-elle.
const BAR_MIN_H: f32 = 3.;
/// L'écart entre les deux fournisseurs d'une même barre.
const BAR_SPLIT: f32 = 2.;
/// Filet d'une ligne de grille.
const HAIRLINE: f32 = 1.;
/// Hauteur de l'en-tête d'un tableau.
const TABLE_HEAD_H: f32 = 32.;

struct TaskRow {
    id: String,
    title: String,
    totals: Totals,
    budget: Option<(u8, String)>,
}

impl Workspace {
    pub(crate) fn render_costs(&mut self, cx: &mut Context<Self>) -> Page {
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

        let (reading, error, read_at) = codex_status;
        let refresh = if reading {
            ui::button_busy("codex-refresh", "Lecture…", ButtonKind::Secondary, false)
        } else {
            ui::button_icon("codex-refresh", IconName::Refresh, "Relire les limites", ButtonKind::Secondary, false)
                .tooltip(ui::tooltip("Relire les limites de Codex maintenant ; celles de Claude arrivent avec chaque session"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.agents.refresh_codex_limits();
                    cx.notify();
                }))
        };

        if ledger.total.runs == 0 && ledger.limits.is_empty() {
            return Page::new(empty_page(
                IconName::Gauge,
                "Aucun lancement mesuré pour l’instant",
                "Chaque lancement d’agent sera compté ici : jetons, coût équivalent au prix de l’API, et limites des abonnements telles que les CLI les rapportent.",
            ))
            .action(refresh);
        }

        let today = ledger.since(now, 1);
        let summary = match today.runs {
            0 => format!("Rien aujourd’hui · {} jetons depuis le début", format_tokens(ledger.total.tokens.billable())),
            n => format!(
                "Aujourd’hui : {} jetons · {} éq. API · {}",
                format_tokens(today.tokens.billable()),
                format_cents(today.cost_cents),
                ui::plural(n as usize, "lancement")
            ),
        };

        let body = div()
            .flex()
            .flex_col()
            .gap(u(sp::S11))
            .child(limits_section(&ledger, &answers, (reading, error, read_at), now, offset))
            .child(totals_section(&ledger, now))
            .child(days_section(&ledger, now))
            .when(!tasks.is_empty(), |d| d.child(tasks_section(tasks)))
            .when(!ledger.recent.is_empty(), |d| d.child(runs_section(&ledger, now, offset)));
        Page::new(body).summary(summary).action(refresh)
    }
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

/// Un tableau : en-tête en capitales, lignes aérées qui
/// s'éclairent au survol, aucun filet.
fn table(header: impl IntoIterator<Item = Div>, rows: impl IntoIterator<Item = Div>) -> Div {
    ui::card()
        .flex()
        .flex_col()
        .p(u(sp::S3))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S6))
                .h(u(TABLE_HEAD_H))
                .px(u(sp::S5))
                .text_size(u(text::XS))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_disabled())
                .children(header),
        )
        .children(rows.into_iter().map(|r| {
            r.flex()
                .items_center()
                .gap(u(sp::S6))
                .min_h(u(size::ROW_TALL))
                .px(u(sp::S5))
                .rounded(u(radius::MD))
                .text_size(u(text::SM))
                .hover(|s| s.bg(theme::bg_hover()))
        }))
}

/// Un en-tête de colonne, en petites capitales.
fn head(width: Option<f32>, end: bool, t: &str) -> Div {
    cell(width, end).child(t.to_uppercase())
}

// ------------------------------------------------------------ limites

fn limits_section(
    ledger: &Ledger,
    answers: &HashMap<String, bool>,
    (reading, error, read_at): (bool, Option<String>, Option<u64>),
    now: u64,
    offset: i32,
) -> Div {
    let claude: Vec<&UsageLimit> = ledger.current(Provider::Claude, now).collect();
    let codex: Vec<&UsageLimit> = ledger.current(Provider::Codex, now).collect();
    // L'erreur de lecture ne se dit qu'une fois : dans la carte de Codex
    // s'il n'a encore rien rapporté, sinon sous les cartes.
    let error_below = error.clone().filter(|_| !reading && !codex.is_empty());
    let cards = div()
        .flex()
        .flex_wrap()
        .gap(u(sp::S6))
        .when(claude.is_empty(), |d| {
            d.child(limit_placeholder(Provider::Claude, "Sessions", "Pas encore observée : Claude Code rapporte ses limites au lancement d’une session."))
        })
        .children(claude.into_iter().map(|l| limit_card(l, answers.get(&l.key()).copied(), l.observed_at, now, offset)))
        .when(codex.is_empty(), |d| {
            let text = match (&error, reading) {
                (_, true) => "Lecture auprès de Codex…".to_owned(),
                (Some(e), false) => format!("Lecture impossible : {e}"),
                (None, false) => "Pas encore lue : Atlas Editor la lit au démarrage et après chaque lancement de Codex.".to_owned(),
            };
            d.child(limit_placeholder(Provider::Codex, "Manager et relecture", &text))
        })
        .children(codex.into_iter().map(|l| {
            let seen = read_at.map_or(l.observed_at, |r| r.max(l.observed_at));
            limit_card(l, answers.get(&l.key()).copied(), seen, now, offset)
        }));
    section("Abonnements", None, Some("Claude les rapporte à chaque session ; Codex à chaque lancement, ou à la demande".into()), cards).when_some(error_below, |d, e| {
        d.child(div().text_size(u(text::XS)).text_color(Tone::Danger.text()).child(format!("Dernière lecture de Codex impossible : {e}")))
    })
}

fn limit_shell() -> Div {
    ui::card().flex().flex().flex_col().gap(u(sp::S5)).flex_1().min_w(u(LIMIT_MIN_W)).px(u(sp::S8)).py(u(sp::S7))
}

/// Le nom d'une limite : la pastille du fournisseur, puis « Claude · semaine ».
fn limit_name(p: Provider, window: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .text_size(u(text::SM))
        .text_color(theme::text_secondary())
        .child(div().flex_none().size(u(8.)).rounded_full().bg(provider_ink(p)))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(p.label()))
        .child(div().text_color(theme::text_disabled()).child("·"))
        .child(window.to_owned())
}

fn limit_placeholder(p: Provider, window: &str, body: &str) -> Div {
    limit_shell()
        .child(limit_name(p, window))
        .child(ui::display("—", text::XL).text_color(theme::text_disabled()))
        .child(gauge(0, theme::bg_active(), 0.))
        .child(div().text_size(u(text::SM)).text_color(theme::text_tertiary()).line_height(relative(leading::NORMAL)).child(body.to_owned()))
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
            "Atlas Editor ne lance plus de session avant la réinitialisation.".to_owned()
        } else {
            "Plus de manager ni de relecture avant la réinitialisation ; tu relis seul.".to_owned()
        })
    } else if limit.percent >= QUOTA_ASK_PERCENT {
        Some(match (accepted, claude) {
            (Some(true), true) => "Tu as choisi de continuer : les sessions partent jusqu’à la limite.".to_owned(),
            (Some(false), true) => "Tu as choisi d’attendre : aucune session avant la réinitialisation.".to_owned(),
            (None, true) => format!("Au-delà de {QUOTA_ASK_PERCENT} %, Atlas Editor te demande avant de lancer une session."),
            (Some(true), false) => "Tu as choisi de continuer : manager et relecture travaillent jusqu’à la limite.".to_owned(),
            (Some(false), false) => "Tu as choisi d’attendre : ni manager ni relecture avant la réinitialisation.".to_owned(),
            (None, false) => format!("Au-delà de {QUOTA_ASK_PERCENT} %, Atlas Editor te demande avant de lancer le manager ou la relecture."),
        })
    } else if limit.percent >= QUOTA_WARN_PERCENT && claude {
        Some("Le manager en est informé : il découpe plus court.".to_owned())
    } else {
        None
    };
    let fill = tone.map_or_else(|| provider_ink(limit.provider), Tone::solid);
    let reset = limit.resets_at.map(|r| format!("Réinitialisée {}, dans {}", format_moment(r, now, offset), format_duration(r.saturating_sub(now))));
    limit_shell()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(u(sp::S4))
                .child(limit_name(limit.provider, &ui::capitalize(limit.window_label())))
                .child(match status {
                    Some((label, t)) => ui::pill(label, Some(t), true).into_any_element(),
                    None => ui::meta(format!("Lue {}", ui::ago(seen, now))).into_any_element(),
                }),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(u(sp::S3))
                .child(ui::display(limit.percent.to_string(), text::XL).when_some(tone, |d, t| d.text_color(t.text())))
                .child(div().text_size(u(text::MD)).text_color(theme::text_tertiary()).child("% utilisés")),
        )
        .child(gauge(limit.percent, fill, warn_mark()))
        .when_some(reset, |d, r| d.child(ui::meta(r)))
        .when_some(consequence, |d, c| {
            d.child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(tone.map_or(theme::text_secondary(), Tone::text)).child(c))
        })
        .when(status.is_some(), |d| d.child(ui::meta(format!("Lue {}", ui::ago(seen, now)))))
}

// ------------------------------------------------------------ totaux

fn totals_section(ledger: &Ledger, now: u64) -> Div {
    section(
        "Consommation",
        None,
        Some("Jetons hors relectures de cache ; coût au prix public de l’API, même sur abonnement".into()),
        figures([
            kpi("aujourd’hui", ledger.since(now, 1)),
            kpi("sur 7 jours", ledger.since(now, 7)),
            kpi("sur 30 jours", ledger.since(now, 30)),
            kpi("depuis le début", ledger.total),
        ]),
    )
}

fn kpi(label: &str, t: Totals) -> Div {
    let runs = match t.runs {
        0 => "Aucun lancement".to_owned(),
        n => ui::capitalize(&ui::plural(n as usize, "lancement")),
    };
    big_figure(format_tokens(t.tokens.billable()), format!("jetons {label}"), None)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .mt(u(sp::S3))
                .text_size(u(text::XS))
                .line_height(relative(leading::NORMAL))
                .font_features(theme::tabular())
                .text_color(theme::text_tertiary())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(u(sp::S4))
                        .child(provider_line(Provider::Claude, t.claude_tokens))
                        .child(provider_line(Provider::Codex, t.codex_tokens)),
                )
                .child(format!("{runs} · {} éq. API", format_cents(t.cost_cents)))
                .child(format!("Cache relu : {} jetons", format_tokens(t.tokens.cache_read))),
        )
}

/// « ● Claude 862 k »
fn provider_line(p: Provider, n: u64) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S2))
        .child(div().flex_none().size(u(7.)).rounded_full().bg(provider_ink(p)))
        .child(format!("{} {}", p.label(), format_tokens(n)))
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
    let days: Vec<(i64, Totals)> = (today - DAYS_SHOWN + 1..=today).map(|d| (d, ledger.days.get(&d).copied().unwrap_or_default())).collect();
    let max = days.iter().map(|(_, t)| t.claude_tokens + t.codex_tokens).max().unwrap_or(0);
    let step = nice_step(max.div_ceil(GRID_LINES));
    let top = step * GRID_LINES;
    let shown = days.len();
    let frac = |k: u64| k as f32 / GRID_LINES as f32;
    let fortnight = days.iter().fold(0u64, |acc, (_, t)| acc + t.claude_tokens + t.codex_tokens);

    // L'échelle à gauche : une valeur par ligne de grille, posée juste au-dessus.
    let scale = div()
        .relative()
        .flex_none()
        .w(u(SCALE_W))
        .h(u(CHART_HEIGHT))
        .text_size(u(text::XXS))
        .line_height(relative(1.))
        .font_features(theme::tabular())
        .text_color(theme::text_disabled())
        .children((0..=GRID_LINES).map(|k| {
            div().absolute().right_0().bottom(relative(frac(k))).pb(u(sp::S1)).whitespace_nowrap().child(if k == 0 { "0".to_owned() } else { format_tokens(step * k) })
        }));
    let bars = div()
        .relative()
        .h(u(CHART_HEIGHT))
        .border_b_1()
        .border_color(theme::border_default())
        .children((1..=GRID_LINES).map(|k| div().absolute().left_0().right_0().bottom(relative(frac(k))).h(u(HAIRLINE)).bg(theme::edge_light())))
        .child(div().absolute().inset_0().flex().items_end().gap(u(sp::S3)).children(days.iter().map(|&(day, t)| day_column(day, t, top, day == today))));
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
    section("Les 14 derniers jours", None, Some("Survole une barre pour le détail du jour".into()), {
        ui::card()
            .flex()
            .flex_col()
            .gap(u(sp::S7))
            .px(u(sp::S9))
            .py(u(sp::S8))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(u(sp::S6))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(u(sp::S4))
                            .child(ui::display(format_tokens(fortnight), text::XL))
                            .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child("jetons en deux semaines")),
                    )
                    .child(div().flex().gap(u(sp::S7)).pb(u(sp::S2)).child(legend(Provider::Claude)).child(legend(Provider::Codex))),
            )
            .child(div().flex().gap(u(sp::S4)).pt(u(sp::S4)).child(scale).child(div().flex().flex_col().gap(u(sp::S3)).flex_1().min_w_0().child(bars).child(labels)))
    })
}

/// La couleur de chaque fournisseur, en légende.
fn legend(p: Provider) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S3))
        .text_size(u(text::XS))
        .text_color(theme::text_secondary())
        .child(div().flex_none().w(u(12.)).h(u(8.)).rounded(u(2.)).bg(provider_ink(p)))
        .child(p.label())
}

/// Une colonne du graphique : Codex au-dessus de Claude, deux blocs arrondis
/// séparés d'un filet ; les chiffres sont dans l'infobulle.
fn day_column(day: i64, t: Totals, top: u64, today: bool) -> impl IntoElement {
    let total = t.claude_tokens + t.codex_tokens;
    let h = |n: u64| relative(n as f32 / top.max(1) as f32);
    let tip = if total == 0 {
        format!("{} · aucun jeton", format_day(day))
    } else {
        format!(
            "{} · {} jetons — Claude {} · Codex {} · {} · {} éq. API",
            format_day(day),
            format_tokens(total),
            format_tokens(t.claude_tokens),
            format_tokens(t.codex_tokens),
            ui::plural(t.runs as usize, "lancement"),
            format_cents(t.cost_cents)
        )
    };
    let segment = |n: u64, p: Provider| div().flex_none().w_full().max_w(u(BAR_MAX_W)).h(h(n)).min_h(u(BAR_MIN_H)).rounded(u(radius::XS)).bg(provider_ink(p));
    div()
        .id(ElementId::Name(format!("cost-day-{day}").into()))
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .gap(u(BAR_SPLIT))
        .flex_1()
        .min_w_0()
        .h_full()
        .pt(u(sp::S2))
        .rounded_t(u(radius::SM))
        .when(today, |d| d.bg(theme::bg_hover()))
        .hover(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(tip))
        .when(t.codex_tokens > 0, |d| d.child(segment(t.codex_tokens, Provider::Codex)))
        .when(t.claude_tokens > 0, |d| d.child(segment(t.claude_tokens, Provider::Claude)))
}

// ------------------------------------------------------------ par tâche

fn tasks_section(tasks: Vec<TaskRow>) -> Div {
    let rows = tasks.into_iter().map(|t| {
        let (percent, label) = t.budget.unwrap_or((0, String::new()));
        div()
            .child(cell(Some(COL_ID), false).child(ui::copy_id("cost-task", t.id)))
            .child(cell(None, false).child(div().truncate().child(t.title)))
            .child(cell(Some(COL_RUNS), true).text_color(theme::text_secondary()).child(figure(t.totals.runs.to_string())))
            .child(cell(Some(COL_TOKENS), true).font_weight(FontWeight::MEDIUM).child(figure(format_tokens(t.totals.tokens.billable()))))
            .child(
                cell(Some(COL_BUDGET), false)
                    .gap(u(sp::S4))
                    .child(div().w(u(64.)).flex_none().child(gauge(percent, level_tone(percent).map_or(theme::text_tertiary(), Tone::solid), warn_mark())))
                    .child(div().min_w_0().truncate().child(ui::meta(label))),
            )
            .child(cell(Some(COL_COST), true).text_color(theme::text_secondary()).child(figure(format_cents(t.totals.cost_cents))))
    });
    section(
        "Par tâche",
        None,
        Some("Les plus coûteuses d’abord".into()),
        table(
            [
                head(Some(COL_ID), false, "Tâche"),
                head(None, false, "Titre"),
                head(Some(COL_RUNS), true, "Lancements"),
                head(Some(COL_TOKENS), true, "Jetons"),
                head(Some(COL_BUDGET), false, "Budget"),
                head(Some(COL_COST), true, "Éq. API"),
            ],
            rows,
        ),
    )
}

// ------------------------------------------------------------ lancements

fn runs_section(ledger: &Ledger, now: u64, offset: i32) -> Div {
    let runs: Vec<&Run> = ledger.recent.iter().rev().take(RECENT_SHOWN).collect();
    section(
        "Derniers lancements",
        None,
        Some(ui::plural(runs.len(), "lancement").into()),
        table(
            [
                head(Some(COL_WHEN), false, "Quand"),
                head(None, false, "Agent"),
                head(Some(COL_ID), false, "Cible"),
                head(Some(COL_TIME), true, "Durée"),
                head(Some(COL_TOKENS), true, "Jetons"),
                head(Some(COL_COST), true, "Éq. API"),
                head(Some(COL_OUTCOME), true, "Issue"),
            ],
            runs.into_iter().enumerate().map(|(i, r)| run_row(i, r, now, offset)),
        ),
    )
}

fn run_row(i: usize, r: &Run, now: u64, offset: i32) -> Div {
    let what = match (r.provider, r.role) {
        (Provider::Codex, RunRole::Reviewer) => "Codex · relecture",
        (Provider::Codex, _) => "Codex",
        (Provider::Claude, RunRole::Session) => "Claude Code",
        (Provider::Claude, RunRole::Reviewer) => "Claude · relecture",
        (Provider::Claude, _) => "Claude",
    };
    let outcome = match r.outcome {
        RunOutcome::Done => ui::pill("Terminé", Some(Tone::Success), true),
        RunOutcome::Failed => ui::pill("Échec", Some(Tone::Danger), true),
        RunOutcome::Stopped => ui::pill("Arrêté", None, true),
    };
    let target = r.task.clone().or_else(|| r.intent.clone()).unwrap_or_default();
    div()
        .child(
            cell(Some(COL_WHEN), false).child(
                div()
                    .id(ElementId::Name(format!("run-when-{i}").into()))
                    .whitespace_nowrap()
                    .text_color(theme::text_tertiary())
                    .text_size(u(text::XS))
                    .tooltip(ui::tooltip(ui::capitalize(&format_moment(r.ended_at, now, offset))))
                    .child(ui::ago(r.ended_at, now)),
            ),
        )
        .child(
            cell(None, false)
                .gap(u(sp::S4))
                .child(div().flex_none().size(u(7.)).rounded_full().bg(provider_ink(r.provider)))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(r.agent.clone()))
                .child(div().min_w_0().truncate().child(ui::meta(r.model.clone().unwrap_or_else(|| what.to_owned())))),
        )
        .child(cell(Some(COL_ID), false).when(!target.is_empty(), |c| c.child(ui::copy_id(format!("run-{i}").as_str(), target))))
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
