//! Coûts : ce que les agents consomment, et ce que les abonnements disent de
//! leurs limites. « Un compteur de vitesse » : des chiffres sobres, des jauges
//! grises qui ne prennent la couleur qu'au-delà d'un seuil. Rien n'est estimé :
//! tout vient de ce que les CLI ont rapporté, lancement par lancement.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, div, relative};
use zyvro_core::cost::{Ledger, Provider, QUOTA_ASK_PERCENT, Run, RunOutcome, RunRole, Totals, UsageLimit, format_cents, format_tokens};
use zyvro_core::model::Level;
use zyvro_core::text::{format_day, format_duration, format_moment};
use zyvro_core::decision::DecisionKind;
use zyvro_core::{Actor, IconName};
use zyvro_engine::engine::{local_offset_minutes, now_ms};

use super::{empty_state, mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Jours montrés dans l'histogramme.
const DAYS_SHOWN: i64 = 14;
const CHART_HEIGHT: f32 = 120.;
const RECENT_SHOWN: usize = 25;
const TASKS_SHOWN: usize = 12;

/// Les teintes des fournisseurs, les mêmes que sur l'écran Agents.
const CLAUDE: Tone = Tone::Running;
const CODEX: Tone = Tone::Success;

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
            .gap(u(28.))
            .child(limits_section(&ledger, &answers, codex_status, now, offset, cx))
            .child(totals_section(&ledger, now))
            .child(days_section(&ledger, now))
            .when(!tasks.is_empty(), |d| d.child(tasks_section(tasks)))
            .when(!ledger.recent.is_empty(), |d| d.child(runs_section(&ledger, now)))
            .into_any_element()
    }
}

fn level_tone(percent: u8) -> Option<Tone> {
    match Level::of(percent) {
        Level::Calm => None,
        Level::Warn => Some(Tone::Drift),
        Level::Critical => Some(Tone::Danger),
    }
}

fn section(title: &str, hint: Option<&str>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(u(12.))
                .child(section_title(title, None))
                .when_some(hint, |d, h| d.child(div().text_size(u(11.5)).text_color(theme::text_tertiary()).child(h.to_owned()))),
        )
}

fn small(text: impl Into<String>) -> Div {
    div().text_size(u(11.5)).text_color(theme::text_tertiary()).child(text.into())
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
    let refresh = ui::button("codex-refresh", if reading { "Lecture…" } else { "Relire Codex" }, ButtonKind::Ghost, None, true)
        .on_click(cx.listener(|this, _, _, cx| {
            this.agents.refresh_codex_limits();
            cx.notify();
        }));
    section("Limites des abonnements", Some("Claude les rapporte à chaque session ; Codex à chaque lancement, ou à la demande"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(u(12.))
                .when(claude.is_empty(), |d| {
                    d.child(limit_placeholder(
                        "Claude · sessions",
                        CLAUDE,
                        "Pas encore observée : Claude Code rapporte ses limites au lancement d’une session.",
                    ))
                })
                .children(claude.into_iter().map(|l| limit_card(l, answers.get(&l.key()).copied(), l.observed_at, now, offset)))
                .when(codex.is_empty(), |d| {
                    let text = match (&error, reading) {
                        (_, true) => "Lecture auprès de Codex…".to_owned(),
                        (Some(e), false) => format!("Lecture impossible : {e}"),
                        (None, false) => "Pas encore lue : Zyvro la lit au démarrage et après chaque lancement de Codex.".to_owned(),
                    };
                    d.child(limit_placeholder("Codex · manager et relecteur", CODEX, &text))
                })
                .children(codex.into_iter().map(|l| {
                    let seen = read_at.map_or(l.observed_at, |r| r.max(l.observed_at));
                    limit_card(l, answers.get(&l.key()).copied(), seen, now, offset)
                })),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(10.))
                .child(refresh)
                .when_some(error.filter(|_| !reading), |d, e| d.child(small(format!("Dernière lecture de Codex impossible : {e}")))),
        )
}

fn limit_shell() -> Div {
    ui::card().flex().flex_col().gap(u(10.)).w(u(340.)).p(u(16.))
}

fn provider_title(title: &str, tone: Tone) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .child(div().flex_none().size(u(8.)).rounded_full().bg(tone.solid()))
        .child(div().text_size(u(12.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
}

fn limit_placeholder(title: &str, tone: Tone, text: &str) -> Div {
    limit_shell().child(provider_title(title, tone)).child(
        div().text_size(u(12.)).text_color(theme::text_secondary()).line_height(relative(1.5)).child(text.to_owned()),
    )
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
            "Zyvro ne lance plus de session avant la réinitialisation."
        } else {
            "Plus de manager ni de relecteur avant la réinitialisation ; tu relis seul."
        })
    } else if limit.percent >= QUOTA_ASK_PERCENT {
        Some(match (accepted, claude) {
            (Some(true), true) => "Tu as choisi de continuer : les sessions partent jusqu’à la limite.",
            (Some(false), true) => "Tu as choisi d’attendre : aucune session avant la réinitialisation.",
            (None, true) => "Au-delà de 90 %, Zyvro te demande avant de lancer une session.",
            (Some(true), false) => "Tu as choisi de continuer : manager et relecteur travaillent jusqu’à la limite.",
            (Some(false), false) => "Tu as choisi d’attendre : ni manager ni relecteur avant la réinitialisation.",
            (None, false) => "Au-delà de 90 %, Zyvro te demande avant de lancer le manager ou le relecteur.",
        })
    } else if limit.percent >= 80 && claude {
        Some("Le manager en est informé : il découpe plus court.")
    } else {
        None
    };
    limit_shell()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(provider_title(
                    &format!("{} · {}", limit.provider.label(), limit.window_label()),
                    if claude { CLAUDE } else { CODEX },
                ))
                .when_some(status, |d, (label, t)| d.child(ui::pill(label, Some(t), true))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(12.))
                .child(
                    div()
                        .w(u(64.))
                        .flex_none()
                        .text_size(u(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tone.map_or(theme::text_primary(), Tone::text))
                        .child(format!("{} %", limit.percent)),
                )
                .child(ui::meter(limit.percent, tone, 230., 0.8)),
        )
        .when_some(limit.resets_at, |d, r| {
            d.child(
                div()
                    .text_size(u(12.))
                    .text_color(theme::text_secondary())
                    .child(format!("Réinitialisation {} · dans {}", format_moment(r, now, offset), format_duration(r.saturating_sub(now)))),
            )
        })
        .when_some(consequence, |d, c| d.child(div().text_size(u(12.)).text_color(tone.map_or(theme::text_secondary(), Tone::text)).child(c)))
        .child(small(format!("Lue {}", ui::ago(seen, now))))
}

// ------------------------------------------------------------ totaux

fn totals_section(ledger: &Ledger, now: u64) -> Div {
    section("Consommation", Some("jetons hors relectures de cache ; coût au prix public de l’API, même sur abonnement")).child(
        div()
            .flex()
            .flex_wrap()
            .gap(u(12.))
            .child(kpi("Aujourd’hui", ledger.since(now, 1)))
            .child(kpi("7 jours", ledger.since(now, 7)))
            .child(kpi("30 jours", ledger.since(now, 30)))
            .child(kpi("Depuis le début", ledger.total)),
    )
}

fn kpi(label: &str, t: Totals) -> Div {
    let runs = match t.runs {
        0 => "aucun lancement".to_owned(),
        1 => "1 lancement".to_owned(),
        n => format!("{n} lancements"),
    };
    ui::card()
        .flex()
        .flex_col()
        .gap(u(6.))
        .w(u(250.))
        .p(u(16.))
        .child(small(label.to_owned()))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(u(6.))
                .child(div().text_size(u(22.)).font_weight(FontWeight::SEMIBOLD).child(format_tokens(t.tokens.billable())))
                .child(small("jetons")),
        )
        .child(
            div()
                .flex()
                .gap(u(10.))
                .text_size(u(11.5))
                .text_color(theme::text_secondary())
                .child(format!("Claude {}", format_tokens(t.claude_tokens)))
                .child(format!("Codex {}", format_tokens(t.codex_tokens))),
        )
        .child(small(format!("{runs} · {} éq. API", format_cents(t.cost_cents))))
        .child(small(format!("Cache relu : {} jetons", format_tokens(t.tokens.cache_read))))
}

// ------------------------------------------------------------ par jour

fn days_section(ledger: &Ledger, now: u64) -> Div {
    let today = ledger.day(now);
    let days: Vec<(i64, Totals)> =
        (today - DAYS_SHOWN + 1..=today).map(|d| (d, ledger.days.get(&d).copied().unwrap_or_default())).collect();
    let max = days.iter().map(|(_, t)| t.claude_tokens + t.codex_tokens).max().unwrap_or(0).max(1);
    section("Par jour", Some("14 derniers jours")).child(
        ui::card()
            .flex()
            .flex_col()
            .gap(u(12.))
            .p(u(16.))
            .child(
                div()
                    .flex()
                    .gap(u(14.))
                    .child(legend("Claude", CLAUDE))
                    .child(legend("Codex", CODEX)),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(u(6.))
                    .children(days.into_iter().map(|(day, t)| day_column(day, t, max, day == today))),
            ),
    )
}

fn legend(label: &str, tone: Tone) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(6.))
        .text_size(u(11.5))
        .text_color(theme::text_secondary())
        .child(div().size(u(8.)).rounded(u(2.)).bg(tone.solid()))
        .child(label.to_owned())
}

fn day_column(day: i64, t: Totals, max: u64, today: bool) -> Div {
    let total = t.claude_tokens + t.codex_tokens;
    let height = |n: u64| if n == 0 { 0. } else { (CHART_HEIGHT * n as f32 / max as f32).max(2.) };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(6.))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .h(u(14.))
                .text_size(u(10.5))
                .text_color(if today { theme::text_primary() } else { theme::text_tertiary() })
                .when(total > 0, |d| d.child(format_tokens(total))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .justify_end()
                .w_full()
                .h(u(CHART_HEIGHT))
                .rounded(u(3.))
                .when(total == 0, |d| d.h(u(2.)).bg(theme::border_subtle()))
                .when(t.codex_tokens > 0, |d| d.child(div().w_full().h(u(height(t.codex_tokens))).rounded_t(u(3.)).bg(CODEX.solid())))
                .when(t.claude_tokens > 0, |d| d.child(div().w_full().h(u(height(t.claude_tokens))).bg(CLAUDE.solid()))),
        )
        .child(
            div()
                .text_size(u(10.5))
                .whitespace_nowrap()
                .text_color(if today { theme::text_primary() } else { theme::text_tertiary() })
                .when(today, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(if today { "auj.".to_owned() } else { format_day(day) }),
        )
}

// ------------------------------------------------------------ par tâche

fn tasks_section(tasks: Vec<TaskRow>) -> Div {
    section("Par tâche", Some("les plus coûteuses d’abord")).child(
        ui::card().overflow_hidden().children(tasks.into_iter().map(|t| {
            let (percent, label) = t.budget.unwrap_or((0, String::new()));
            div()
                .flex()
                .items_center()
                .gap(u(12.))
                .px(u(12.))
                .min_h(u(44.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(div().w(u(44.)).flex_none().child(mono(t.id)))
                .child(div().flex_1().min_w_0().truncate().text_size(u(12.)).child(t.title))
                .child(div().w(u(96.)).flex_none().child(small(match t.totals.runs {
                    1 => "1 lancement".to_owned(),
                    n => format!("{n} lancements"),
                })))
                .child(
                    div()
                        .w(u(80.))
                        .flex_none()
                        .text_size(u(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format_tokens(t.totals.tokens.billable())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .w(u(210.))
                        .flex_none()
                        .child(ui::meter(percent, level_tone(percent), 80., 0.8))
                        .child(small(label)),
                )
                .child(div().w(u(70.)).flex_none().child(small(format_cents(t.totals.cost_cents))))
        })),
    )
}

// ------------------------------------------------------------ lancements

fn runs_section(ledger: &Ledger, now: u64) -> Div {
    section("Derniers lancements", None).child(
        ui::card()
            .overflow_hidden()
            .children(ledger.recent.iter().rev().take(RECENT_SHOWN).map(|r| run_row(r, now))),
    )
}

fn run_row(r: &Run, now: u64) -> Div {
    let (tone, what) = match (r.provider, r.role) {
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
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .px(u(12.))
        .min_h(u(44.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(div().w(u(90.)).flex_none().child(small(ui::ago(r.ended_at, now))))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .w(u(220.))
                .flex_none()
                .child(div().flex_none().size(u(8.)).rounded_full().bg(tone.solid()))
                .child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(r.agent.clone()))
                .child(small(r.model.clone().unwrap_or_else(|| what.to_owned()))),
        )
        .child(div().w(u(44.)).flex_none().child(mono(target)))
        .child(div().w(u(70.)).flex_none().child(small(format_duration(r.ended_at.saturating_sub(r.started_at)))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(u(6.))
                .child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(format_tokens(r.tokens.billable())))
                .child(small(format!("jetons · cache relu {}", format_tokens(r.tokens.cache_read)))),
        )
        .child(div().w(u(70.)).flex_none().child(small(r.cost_cents.map_or_else(|| "—".to_owned(), format_cents))))
        .child(div().w(u(80.)).flex_none().flex().justify_end().child(outcome))
}
