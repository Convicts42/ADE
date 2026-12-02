//! « Maintenant » : tout le projet en un coup d'œil. Les pistes des agents
//! sur la dernière heure (qui a travaillé sur quoi, en parallèle), ce que
//! chacun fait en ce moment, la file des tâches, la consommation, et ce que
//! le projet a accumulé sur la durée.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, SharedString, div, relative};
use zyvro_core::cost::{Provider, RunRole, Totals, format_tokens};
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::{Action, IconName, ProjectState};
use zyvro_engine::engine::now_ms;
use zyvro_engine::{AgentInfo, AgentKind};

use crate::progress::clock;
use crate::screens::{limit_meter, mono, section_title};
use crate::theme::{self, Identity, Tone, radius, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// La fenêtre de la frise.
pub(crate) const WINDOW_MS: u64 = 60 * 60_000;

/// Colonne des noms de piste (en rem : suit le zoom).
const LABEL_W: f32 = 120.;
/// Hauteur d'une piste : un bloc lisible avec un libellé en `text::XXS`.
const TRACK_H: f32 = 22.;
/// Hauteur de la ligne des graduations.
const AXIS_H: f32 = 14.;
/// Les graduations, en fraction de la fenêtre ; « maintenant » est au bord droit.
const TICKS: [(f32, &str); 4] = [(0., "−60 min"), (0.25, "−45"), (0.5, "−30"), (0.75, "−15")];
/// Largeur minimale d'un bloc, pour qu'un passage bref reste visible.
const MIN_BLOCK: f32 = 0.004;
/// Largeurs sous lesquelles une carte ou une cellule passe à la ligne suivante.
const LIVE_CARD_MIN_W: f32 = 280.;
const CELL_MIN_W: f32 = 220.;
/// Colonne des heures d'étape (« 12 min 05 ») dans une carte d'agent.
const STEP_TIME_W: f32 = 56.;
/// Filets de la frise : lignes de grille et trait « maintenant ».
const HAIRLINE: f32 = 1.;
const NOW_LINE: f32 = 2.;

/// Un passage d'agent sur la frise, en fractions de la fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    pub(crate) from: f32,
    pub(crate) to: f32,
    /// Ce qui est porté (« T-12 », « I-3 »).
    pub(crate) label: String,
    /// Son titre, pour l'infobulle.
    pub(crate) detail: String,
    pub(crate) ms: u64,
    pub(crate) failed: bool,
    pub(crate) live: bool,
}

/// Une piste : un agent à la fois.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Track {
    pub(crate) label: String,
    pub(crate) who: Identity,
    pub(crate) blocks: Vec<Block>,
}

/// Un intervalle de travail, avant d'être placé sur une piste.
struct Span {
    start: u64,
    end: u64,
    label: String,
    detail: String,
    failed: bool,
    live: bool,
}

/// Le nom du fournisseur derrière une identité.
fn provider_name(who: Identity) -> &'static str {
    match who {
        Identity::Claude => "Claude",
        Identity::Gpt => "Codex",
        Identity::Zyvro => "Zyvro",
    }
}

/// Range des intervalles sur le moins de pistes possible (aucun chevauchement
/// sur une piste) : autant de pistes que d'agents en parallèle au plus fort.
fn pack(mut spans: Vec<Span>, name: &str, who: Identity, start: u64, now: u64) -> Vec<Track> {
    spans.sort_by_key(|s| s.start);
    let mut tracks: Vec<(u64, Vec<Block>)> = Vec::new();
    let span_ms = now.saturating_sub(start).max(1) as f32;
    let frac = |t: u64| (t.clamp(start, now) - start) as f32 / span_ms;
    for s in spans {
        let block = Block {
            from: frac(s.start),
            to: frac(s.end).max(frac(s.start) + MIN_BLOCK),
            label: s.label,
            detail: s.detail,
            ms: s.end.saturating_sub(s.start),
            failed: s.failed,
            live: s.live,
        };
        match tracks.iter_mut().find(|(end, _)| *end <= s.start) {
            Some((end, blocks)) => {
                *end = s.end;
                blocks.push(block);
            }
            None => tracks.push((s.end, vec![block])),
        }
    }
    let n = tracks.len();
    tracks
        .into_iter()
        .enumerate()
        .map(|(i, (_, blocks))| Track { label: if n > 1 { format!("{name} {}", i + 1) } else { name.to_owned() }, who, blocks })
        .collect()
}

/// Le titre de ce qu'un agent porte : une tâche, ou une intention.
fn title_of(s: &ProjectState, target: &str) -> String {
    if let Ok(task) = target.parse::<TaskId>() {
        return s.tasks.get(&task).map_or_else(String::new, |t| t.title.clone());
    }
    target.parse::<IntentId>().ok().and_then(|i| s.intents.get(&i)).map_or_else(String::new, |i| i.title())
}

/// Les pistes de la dernière heure : manager, sessions, relecteurs, vérifications.
pub(crate) fn tracks(s: &ProjectState, agents: &[AgentInfo], now: u64) -> Vec<Track> {
    let start = now.saturating_sub(WINDOW_MS);
    let target = |r: &zyvro_core::cost::Run| r.task.clone().or_else(|| r.intent.clone()).unwrap_or_default();
    let mut by_kind: [Vec<Span>; 4] = Default::default();
    for r in s.costs.recent.iter().filter(|r| r.ended_at > start) {
        let i = match r.role {
            RunRole::Manager => 0,
            RunRole::Session => 1,
            RunRole::Reviewer => 2,
        };
        let label = target(r);
        by_kind[i].push(Span { start: r.started_at, end: r.ended_at, detail: title_of(s, &label), label, failed: false, live: false });
    }
    for a in agents {
        let i = match a.kind {
            AgentKind::Manager => 0,
            AgentKind::Session => 1,
            AgentKind::Reviewer => 2,
        };
        by_kind[i].push(Span { start: a.started_at, end: now, label: a.target.clone(), detail: a.title.clone(), failed: false, live: true });
    }
    for (task, runs) in &s.check_runs {
        for run in runs.iter().filter(|r| r.at > start && !r.dirty) {
            let ms: u64 = run.results.iter().map(|x| x.duration_ms).sum();
            let label = task.to_string();
            by_kind[3].push(Span {
                start: run.at.saturating_sub(ms),
                end: run.at,
                detail: title_of(s, &label),
                label,
                failed: !run.passed(),
                live: false,
            });
        }
    }
    let [manager, sessions, reviewers, checks] = by_kind;
    let mut out = Vec::new();
    out.extend(pack(manager, "Manager", Identity::Gpt, start, now));
    out.extend(pack(sessions, "Session", Identity::Claude, start, now));
    out.extend(pack(reviewers, "Relecture", Identity::Gpt, start, now));
    out.extend(pack(checks, "Vérifications", Identity::Zyvro, start, now));
    out
}

/// Une tâche de la file, et ce qui la retient.
struct Queued {
    task: TaskId,
    intent: IntentId,
    title: String,
    why: String,
}

fn queue(s: &ProjectState, blocker: Option<&str>) -> (Vec<Queued>, usize) {
    let mut out = Vec::new();
    for t in s.tasks.values().filter(|t| t.stage == Stage::Ready && t.agent.is_none()) {
        if s.intents.get(&t.intent).is_some_and(|i| i.status == IntentStatus::Dropped) {
            continue;
        }
        let deps: Vec<String> = t.depends_on.iter().filter(|d| !s.task_done(**d)).map(ToString::to_string).collect();
        let why = if !deps.is_empty() {
            format!("Après {}", deps.join(", "))
        } else if let Some((other, path)) = s.overlap_blocker(t).filter(|_| !s.in_flight(t)) {
            format!("Après {other} (même zone : {path})")
        } else if let Some(b) = blocker {
            format!("En pause : {b}")
        } else {
            "Part dès qu’une session est libre".to_owned()
        };
        out.push(Queued { task: t.id, intent: t.intent, title: t.title.clone(), why });
    }
    let proposed = s.intents.values().filter(|i| i.status == IntentStatus::Proposed).count();
    (out, proposed)
}

/// Une section de l'écran : son titre, puis son contenu.
fn section(title: &str, count: Option<usize>, body: impl IntoElement) -> AnyElement {
    div().flex().flex_col().gap(u(sp::S5)).child(section_title(title, count)).child(body).into_any_element()
}

impl Workspace {
    /// La frise, les agents en direct, la file, la consommation et la durée.
    pub(crate) fn render_now(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = now_ms();
        let agents = self.agents.agents();
        let blocker = self.agents.start_blocker().map(|b| b.short);
        let paused = self.agents.paused();
        let (tracks, live, (queued, proposed), limits, today, week, long) = self.engine.read(|s| {
            let live: Vec<(AgentInfo, Option<IntentId>, String)> = agents
                .iter()
                .map(|a| {
                    let (intent, about) = match a.kind {
                        AgentKind::Manager => {
                            let id = a.target.parse::<IntentId>().ok();
                            (id, id.and_then(|i| s.intents.get(&i)).map_or_else(String::new, |i| i.title()))
                        }
                        _ => {
                            let task = a.target.parse::<TaskId>().ok().and_then(|t| s.tasks.get(&t));
                            (task.map(|t| t.intent), task.and_then(|t| s.intents.get(&t.intent)).map_or_else(String::new, |i| i.title()))
                        }
                    };
                    (a.clone(), intent, about)
                })
                .collect();
            let limits: Vec<_> = s.costs.limits.values().filter(|l| l.current(now)).cloned().collect();
            let done = s.intents.values().filter(|i| i.status == IntentStatus::Done).count() + s.chapters.len();
            let knowledge = s.knowledge.iter().filter(|k| k.is_active()).count();
            let map = s.project_map.as_ref().map(|m| (m.version, m.text.chars().count() * 100 / zyvro_core::knowledge::MAP_MAX_CHARS));
            (
                tracks(s, &agents, now),
                live,
                queue(s, blocker.as_deref()),
                limits,
                s.costs.since(now, 1),
                s.costs.since(now, 7),
                (done, knowledge, map, s.costs.total),
            )
        });

        let mut sections = Vec::new();

        // Suspendus : le dire, et proposer de reprendre.
        if paused {
            sections.push(
                ui::banner(
                    Tone::Attention,
                    IconName::Pause,
                    "Agents suspendus",
                    Some("Ceux qui travaillent finissent leur tâche ; aucun autre ne part.".into()),
                )
                .child(ui::actions([ui::button_icon("agents-resume", IconName::Play, "Reprendre", ButtonKind::Secondary, true)
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAgents, w, cx)))]))
                .into_any_element(),
            );
        }

        // Au travail : la frise et les agents en direct.
        let cards: Vec<AnyElement> = live.into_iter().map(|(a, intent, about)| live_card(a, intent, about, now, cx)).collect();
        let n = cards.len();
        sections.push(section(
            "Au travail",
            (n > 0).then_some(n),
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S6))
                .child(timeline(&tracks))
                .when(n > 0, |c| c.child(div().flex().flex_wrap().gap(u(sp::S6)).children(cards))),
        ));

        // La file.
        if !queued.is_empty() || proposed > 0 {
            let count = queued.len();
            let rows: Vec<AnyElement> =
                queued.into_iter().enumerate().map(|(i, q)| queue_row(q, i + 1 == count && proposed == 0, cx)).collect();
            sections.push(section(
                "File d’attente",
                (count > 0).then_some(count),
                ui::card().overflow_hidden().children(rows).when(proposed > 0, |c| {
                    let s = if proposed > 1 { "s" } else { "" };
                    let (verb, it) = if proposed > 1 { ("attendent", "les") } else { ("attend", "le") };
                    c.child(
                        ui::row()
                            .border_color(theme::transparent())
                            .child(ui::dot(Some(Tone::Attention), true))
                            .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child(format!("{proposed} plan{s} proposé{s} {verb} que tu {it} lances"))),
                    )
                }),
            ));
        }

        // Consommation, en bref : les mêmes jauges que sur Coûts.
        sections.push(section(
            "Consommation",
            None,
            ui::card()
                .flex()
                .flex_wrap()
                .gap(u(sp::S9))
                .px(u(sp::S7))
                .py(u(sp::S6))
                .children(limits.iter().map(|l| limit_meter(l, now, None).flex_1().min_w(u(CELL_MIN_W))))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S3))
                        .flex_1()
                        .min_w(u(CELL_MIN_W))
                        .child(tokens_line("Aujourd’hui", &today))
                        .child(tokens_line("7 jours", &week))
                        .child(ui::meta("Le détail par jour et par tâche est dans Coûts.")),
                ),
        ));

        // Le projet sur la durée.
        let (done, knowledge, map, total) = long;
        let (map_value, map_detail) =
            map.map_or_else(|| ("—".to_owned(), "Pas encore écrite".to_owned()), |(v, fill)| (format!("v{v}"), format!("Remplie à {fill} %")));
        sections.push(section(
            "Le projet sur la durée",
            None,
            div()
                .flex()
                .flex_wrap()
                .gap(u(sp::S6))
                .child(ui::stat_tile(several(done, "Intention livrée", "Intentions livrées"), done.to_string(), None, None))
                .child(ui::stat_tile(several(knowledge, "Entrée de savoir", "Entrées de savoir"), knowledge.to_string(), None, None))
                .child(ui::stat_tile("Carte du projet", map_value, Some(map_detail.into()), None))
                .child(ui::stat_tile(
                    several(total.runs as usize, "Lancement d’agent", "Lancements d’agents"),
                    total.runs.to_string(),
                    Some(format!("{} jetons en tout", format_tokens(total.tokens.billable())).into()),
                    None,
                )),
        ));
        sections
    }
}

/// Le libellé accordé d'un chiffre clé.
fn several(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n > 1 { many } else { one }
}

/// « Aujourd’hui   ● Claude 1,2 M   ● Codex 300 k »
fn tokens_line(label: &str, t: &Totals) -> Div {
    let who = |who: Identity, p: Provider| {
        let n = match p {
            Provider::Claude => t.claude_tokens,
            Provider::Codex => t.codex_tokens,
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S3))
            .child(ui::identity_swatch(who))
            .child(div().text_color(theme::text_secondary()).child(p.label()))
            .child(div().font_weight(FontWeight::MEDIUM).font_features(theme::tabular()).child(format_tokens(n)))
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(u(sp::S6))
        .text_size(u(text::SM))
        .child(div().flex_1().min_w(u(sp::S11 * 2.)).text_color(theme::text_tertiary()).child(label.to_owned()))
        .child(who(Identity::Claude, Provider::Claude))
        .child(who(Identity::Gpt, Provider::Codex))
}

/// La frise d'une heure : graduations, lignes de grille, trait « maintenant »,
/// une piste par agent en parallèle.
fn timeline(tracks: &[Track]) -> Div {
    let labels = div()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .w(u(LABEL_W))
        .flex_none()
        .child(div().h(u(AXIS_H)))
        .children(tracks.iter().map(|t| {
            div()
                .flex()
                .items_center()
                .gap(u(sp::S3))
                .h(u(TRACK_H))
                .min_w_0()
                .child(ui::identity_swatch(t.who))
                .child(div().flex_1().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_secondary()).child(t.label.clone()))
        }));
    let axis = div()
        .relative()
        .h(u(AXIS_H))
        .text_size(u(text::XXS))
        .line_height(relative(1.))
        .text_color(theme::text_tertiary())
        .font_features(theme::tabular())
        .children(TICKS.map(|(f, t)| div().absolute().top_0().left(relative(f)).pl(u(sp::S2)).whitespace_nowrap().child(t)))
        .child(div().absolute().top_0().right_0().pr(u(sp::S3)).whitespace_nowrap().text_color(Tone::Accent.text()).child("maintenant"));
    let plot = div()
        .relative()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .flex_1()
        .min_w_0()
        // Les lignes de grille, sous les blocs.
        .children(TICKS.map(|(f, _)| div().absolute().top_0().bottom_0().left(relative(f)).w(u(HAIRLINE)).bg(theme::border_subtle())))
        .child(div().absolute().top_0().bottom_0().right_0().w(u(NOW_LINE)).rounded_full().bg(Tone::Accent.solid()))
        .child(axis)
        .children(tracks.iter().enumerate().map(|(i, t)| div().relative().h(u(TRACK_H)).children(t.blocks.iter().enumerate().map(|(j, b)| block(i, j, t, b)))))
        .when(tracks.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .h(u(TRACK_H))
                    .pl(u(sp::S4))
                    .text_size(u(text::SM))
                    .text_color(theme::text_tertiary())
                    .child("Aucun agent n’a travaillé dans la dernière heure."),
            )
        });
    ui::card().flex().gap(u(sp::S5)).px(u(sp::S7)).py(u(sp::S6)).child(labels).child(plot)
}

/// Un passage sur une piste : libellé tronqué, infobulle, pulsation s'il tourne.
fn block(i: usize, j: usize, t: &Track, b: &Block) -> AnyElement {
    let who = t.who;
    let (bg, border, fg) = if b.failed {
        (Tone::Danger.subtle(), Tone::Danger.border(), Tone::Danger.text())
    } else {
        (who.bg(), if b.live { who.fg() } else { who.border() }, who.fg())
    };
    let what = if b.detail.is_empty() { b.label.clone() } else { format!("{} {}", b.label, b.detail) };
    let state = if b.live {
        ", en cours"
    } else if b.failed {
        ", en échec"
    } else {
        ""
    };
    let tip = format!("{what} · {} · {} · {}{state}", t.label, provider_name(who), ui::elapsed(b.ms));
    let id = format!("now-block-{i}-{j}");
    let el = div()
        .id(ElementId::Name(id.clone().into()))
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(b.from))
        .w(relative((b.to - b.from).max(MIN_BLOCK)))
        .flex()
        .items_center()
        .px(u(sp::S2))
        .rounded(u(radius::XS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .overflow_hidden()
        .text_size(u(text::XXS))
        .text_color(fg)
        .hover(move |s| s.border_color(fg))
        .tooltip(ui::tooltip(tip))
        .child(div().min_w_0().truncate().child(b.label.clone()));
    if b.live { ui::pulse(ElementId::Name(format!("{id}-pulse").into()), el).into_any_element() } else { el.into_any_element() }
}

fn live_card(a: AgentInfo, intent: Option<IntentId>, about: String, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let (role, who) = match a.kind {
        AgentKind::Manager => ("Manager", Identity::Gpt),
        AgentKind::Session => ("Session", Identity::Claude),
        AgentKind::Reviewer => ("Relecture", Identity::Gpt),
    };
    let steps: Vec<_> = a.steps.iter().rev().take(2).cloned().collect();
    let task = a.target.parse::<TaskId>().ok();
    ui::card_tone(Tone::Running)
        .id(SharedString::from(format!("live-{}", a.name)))
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .flex_1()
        .min_w(u(LIVE_CARD_MIN_W))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .on_click(cx.listener(move |this, _, w, cx| {
            if let Some(intent) = intent {
                this.select_intent(intent, w, cx);
                if let Some(task) = task {
                    this.go_review(task, w, cx);
                }
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(ui::running_dot(SharedString::from(format!("live-dot-{}", a.name)), true))
                .child(div().text_size(u(text::SM)).font_weight(FontWeight::MEDIUM).child(role))
                .child(ui::identity_mark(who, provider_name(who)))
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .text_size(u(text::XS))
                        .font_features(theme::tabular())
                        .text_color(theme::text_tertiary())
                        .child(format!("{} · {} jetons", clock(now.saturating_sub(a.started_at)), format_tokens(a.tokens))),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_none().child(mono(a.target.clone())))
                .child(div().flex_1().min_w_0().truncate().text_size(u(text::BASE)).child(a.title.clone())),
        )
        .when(!about.is_empty() && a.kind != AgentKind::Manager, |c| c.child(ui::meta(about).truncate()))
        .children(steps.into_iter().enumerate().map(|(i, s)| {
            div()
                .flex()
                .gap(u(sp::S4))
                .text_size(u(text::XS))
                .child(
                    div()
                        .flex_none()
                        .min_w(u(STEP_TIME_W))
                        .whitespace_nowrap()
                        .font_features(theme::tabular())
                        .text_color(theme::text_tertiary())
                        .child(clock(now.saturating_sub(s.at))),
                )
                .child(div().flex_1().min_w_0().truncate().text_color(if i == 0 { theme::text_primary() } else { theme::text_secondary() }).child(s.text))
        }))
        .into_any_element()
}

fn queue_row(q: Queued, last: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let (intent, task) = (q.intent, q.task);
    ui::row()
        .id(SharedString::from(format!("queued-{task}")))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .when(last, |d| d.border_color(theme::transparent()))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
        .child(ui::dot(None, true))
        .child(div().flex_none().child(mono(task.to_string())))
        .child(div().flex_1().min_w_0().truncate().text_size(u(text::CONTROL)).child(q.title))
        .child(
            div()
                .id(SharedString::from(format!("queued-why-{task}")))
                .min_w_0()
                .max_w(relative(0.45))
                .truncate()
                .text_size(u(text::XS))
                .text_color(theme::text_tertiary())
                .tooltip(ui::tooltip(q.why.clone()))
                .child(q.why),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u64, end: u64, label: &str) -> Span {
        Span { start, end, label: label.into(), detail: String::new(), failed: false, live: false }
    }

    #[test]
    fn parallel_sessions_get_their_own_track() {
        // Deux sessions en même temps, puis une troisième après la première.
        let tracks = pack(vec![span(0, 50, "T-1"), span(10, 90, "T-2"), span(60, 100, "T-3")], "Session", Identity::Claude, 0, 100);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].label, "Session 1");
        assert_eq!(tracks[0].blocks.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["T-1", "T-3"]);
        assert_eq!(tracks[1].blocks[0].label, "T-2");
        assert!((tracks[0].blocks[1].from - 0.6).abs() < 1e-6);
        assert_eq!(tracks[0].blocks[0].ms, 50);
        // Une seule piste garde le nom sans numéro.
        assert_eq!(pack(vec![span(0, 10, "T-1")], "Session", Identity::Claude, 0, 100)[0].label, "Session");
    }
}
