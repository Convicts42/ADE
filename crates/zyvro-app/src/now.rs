//! « Maintenant » : le tableau de bord de l'atelier. Ce qui t'attend dans
//! tout le projet (« Ton tour »), qui travaille sur quoi (« À l'établi »), la
//! dernière heure en pistes, ce qui attend son tour, la consommation, le
//! projet sur la durée, et ce qu'Atlas Editor a fait seul (regroupé).

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, Rgba, SharedString, div, relative};
use zyvro_core::cost::{Provider, RunRole, Totals, format_tokens};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::ids::{DecisionId, IntentId, TaskId};
use zyvro_core::text::format_moment;
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::{Action, IconName, ProjectState};
use zyvro_engine::engine::{local_offset_minutes, now_ms};
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::decisions::resolver;
use crate::screens::{Page, big_figure, figures, limit_meter, provider_ink, quiet, section};
use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// La fenêtre de la frise.
pub(crate) const WINDOW_MS: u64 = 60 * 60_000;

/// Colonne des noms de piste (en rem : suit le zoom).
const LABEL_W: f32 = 132.;
/// Hauteur d'une piste : un bloc lisible avec un libellé en `text::XXS`.
const TRACK_H: f32 = 24.;
/// Hauteur de la ligne des graduations.
const AXIS_H: f32 = 16.;
/// Les graduations, en fraction de la fenêtre ; « maintenant » est au bord droit.
const TICKS: [(f32, &str); 4] = [(0., "−60 min"), (0.25, "−45"), (0.5, "−30"), (0.75, "−15")];
/// Largeur minimale d'un bloc, pour qu'un passage bref reste visible.
const MIN_BLOCK: f32 = 0.006;
/// Une carte d'agent passe à la ligne sous cette largeur : deux par ligne à 100 %.
const BENCH_MIN_W: f32 = 320.;
/// La marque d'un agent (tuile teintée de son identité).
const MARK: f32 = 32.;
/// Étapes montrées dans une carte d'agent.
const STEPS_SHOWN: usize = 3;
/// Une jauge de consommation ne se serre pas sous cette largeur.
const CELL_MIN_W: f32 = 220.;
/// Filets de la frise : lignes de grille et trait « maintenant ».
const HAIRLINE: f32 = 1.;
const NOW_LINE: f32 = 2.;
/// Groupes montrés dans « Ce qu'Atlas Editor a fait seul ».
const DONE_SHOWN: usize = 10;
/// Événements lus pour les former.
const DONE_READ: usize = 80;
/// Au-delà, le texte d'un événement prend sa ligne et son compte passe dessous.
const LONG_EVENT: usize = 90;
/// Un libellé commun plus court ne dit plus rien : on garde le dernier texte.
const COMMON_MIN_CHARS: usize = 12;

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
        Identity::Atlas => "Atlas Editor",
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
    out.extend(pack(checks, "Vérifications", Identity::Atlas, start, now));
    out
}

/// Une tâche de la file, et ce qui la retient.
struct Queued {
    task: TaskId,
    intent: IntentId,
    title: String,
    why: String,
}

fn queue(s: &ProjectState, blocker: Option<&str>) -> Vec<Queued> {
    let mut out = Vec::new();
    for t in s.tasks.values().filter(|t| t.stage == Stage::Ready && t.agent.is_none()) {
        if s.intents.get(&t.intent).is_some_and(|i| i.status == IntentStatus::Dropped) {
            continue;
        }
        let why = ready_wait(s, t, blocker);
        out.push(Queued { task: t.id, intent: t.intent, title: t.title.clone(), why });
    }
    out
}

/// Pourquoi une tâche prête n'est pas encore partie, en une phrase ; `blocker` :
/// ce qui retient toutes les tâches (pause, limite, outil manquant).
pub(crate) fn ready_wait(s: &ProjectState, t: &zyvro_core::work::Task, blocker: Option<&str>) -> String {
    use zyvro_core::work::Flag;
    let deps: Vec<String> = t.depends_on.iter().filter(|d| !s.task_done(**d)).map(ToString::to_string).collect();
    match s.effective_flag(t) {
        Some(Flag::Failed) => return "En échec : « Relancer » ou « Clore », dans sa revue".to_owned(),
        Some(Flag::Interrupted) => return "Arrêtée : « Relancer » ou « Clore », dans sa revue".to_owned(),
        Some(Flag::Waiting) => return "T’attend : une décision est ouverte pour elle".to_owned(),
        _ => {}
    }
    if !deps.is_empty() {
        format!("Après {} (pas encore {})", deps.join(", "), ui::plural_word(deps.len(), "fusionnée"))
    } else if let Some((other, path)) = s.overlap_blocker(t).filter(|_| !s.in_flight(t)) {
        format!("Après {other} (même zone : {path})")
    } else if zyvro_core::budget::reached(s, t.intent) {
        "Plafond de son intention atteint : relève-le dans son fil".to_owned()
    } else if let Some(b) = blocker {
        format!("En pause : {b}")
    } else {
        "Part dès qu’une session est libre".to_owned()
    }
}

/// Une décision ouverte dans le fil d'une intention : une ligne qui y mène.
struct Turn {
    id: DecisionId,
    kind: DecisionKind,
    title: String,
    intent: IntentId,
    intent_title: String,
    task: Option<TaskId>,
    at: u64,
}

/// Ce qu'Atlas Editor a fait seul (ou ce qu'on lui a répondu), avant regroupement.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Done {
    pub(crate) at: u64,
    pub(crate) icon: IconName,
    pub(crate) tone: Option<Tone>,
    pub(crate) text: String,
}

/// Des événements semblables qui se suivent, en une ligne.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DoneGroup {
    /// Le plus récent.
    pub(crate) latest: u64,
    /// Le plus ancien.
    pub(crate) oldest: u64,
    pub(crate) icon: IconName,
    pub(crate) tone: Option<Tone>,
    /// Ce qu'ils ont en commun (le texte entier s'il n'y en a qu'un).
    pub(crate) text: String,
    /// Chaque occurrence, du plus récent au plus ancien : (moment, texte).
    pub(crate) items: Vec<(u64, String)>,
}

/// La forme d'un texte, chiffres effacés : « 2 commits » et « 12 commits » se ressemblent.
fn shape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Ce que des textes semblables disent en commun : leur début, coupé avant
/// la partie qui change (« main a suivi la branche d'Atlas Editor »).
fn common_text(texts: &[String]) -> String {
    let first = texts.first().cloned().unwrap_or_default();
    if texts.iter().all(|t| *t == first) {
        return first.trim_end_matches('.').to_owned();
    }
    let mut prefix: Vec<char> = first.chars().collect();
    for t in &texts[1..] {
        let n = prefix.iter().zip(t.chars()).take_while(|(a, b)| **a == *b).count();
        prefix.truncate(n);
    }
    let prefix: String = prefix.into_iter().collect();
    // Coupé à la dernière articulation : deux-points, virgule, parenthèse, sinon un mot entier.
    let cut = [" : ", ": ", ", ", " ("].iter().filter_map(|sep| prefix.rfind(sep)).max().or_else(|| prefix.rfind(' ')).unwrap_or(prefix.len());
    let common = prefix[..cut].trim_end_matches([' ', ':', ',', '.', '·', '—', '-']).to_owned();
    if common.chars().count() < COMMON_MIN_CHARS { first.trim_end_matches('.').to_owned() } else { common }
}

/// Regroupe les événements semblables qui se suivent (du plus récent au plus ancien).
pub(crate) fn group_done(events: Vec<Done>) -> Vec<DoneGroup> {
    let mut groups: Vec<(String, DoneGroup)> = Vec::new();
    for e in events {
        let key = shape(&e.text);
        match groups.last_mut() {
            Some((k, g)) if *k == key && g.icon == e.icon => {
                g.oldest = e.at;
                g.items.push((e.at, e.text));
            }
            _ => groups.push((key, DoneGroup { latest: e.at, oldest: e.at, icon: e.icon, tone: e.tone, text: String::new(), items: vec![(e.at, e.text)] })),
        }
    }
    groups
        .into_iter()
        .map(|(_, mut g)| {
            let texts: Vec<String> = g.items.iter().map(|(_, t)| t.clone()).collect();
            g.text = if texts.len() == 1 { texts[0].clone() } else { common_text(&texts) };
            g
        })
        .collect()
}

/// « 14:05 » en heure locale.
/// Lignes montrées par sorte dans le résumé d'une absence.
const AWAY_ROWS: usize = 6;

fn clock(ms: u64, offset: i32) -> String {
    let local = ms as i64 + i64::from(offset) * 60_000;
    let minutes = local.rem_euclid(86_400_000) / 60_000;
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Une durée en chronomètre : « 3:12 », « 1:04:09 ».
fn stopwatch(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// « depuis 14 h 02 », « depuis hier à 9 h ».
fn since(ms: u64, now: u64, offset: i32) -> String {
    let moment = format_moment(ms, now, offset);
    match moment.strip_prefix("aujourd’hui à ") {
        Some(time) => format!("depuis {time}"),
        None => format!("depuis {moment}"),
    }
}

impl Workspace {
    /// L'écran « Maintenant ».
    pub(crate) fn render_atelier(&mut self, cx: &mut Context<Self>) -> Page {
        let now = now_ms();
        let offset = local_offset_minutes();
        let agents = self.agents.agents();
        let blocker = self.agents.start_blocker().map(|b| b.short);
        let paused = self.agents.paused();
        let data = self.engine.read(|s| {
            let mut turns = Vec::new();
            let mut here: Vec<Decision> = Vec::new();
            for d in s.open_decisions() {
                match s.intent_of(d) {
                    Some(intent) => turns.push(Turn {
                        id: d.id,
                        kind: d.kind,
                        title: d.title.clone(),
                        intent,
                        intent_title: s.intents.get(&intent).map_or_else(|| intent.to_string(), |i| i.title()),
                        task: d.task,
                        at: d.created_at,
                    }),
                    None => here.push(d.clone()),
                }
            }
            // Les plus anciennes d'abord : elles attendent depuis le plus longtemps.
            turns.sort_by_key(|t| t.at);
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
            let delivered = s.intents.values().filter(|i| i.status == IntentStatus::Done).count() + s.chapters.len();
            let knowledge = s.knowledge.iter().filter(|k| k.is_active()).count();
            let map = s.project_map.as_ref().map(|m| (m.version, m.text.chars().count() * 100 / zyvro_core::knowledge::MAP_MAX_CHARS));
            let mut done: Vec<Done> = s.notices.iter().map(|n| Done { at: n.at, icon: IconName::Info, tone: None, text: n.text.clone() }).collect();
            done.extend(s.decisions.values().filter(|d| !d.is_open() && s.intent_of(d).is_none()).filter_map(|d| {
                let r = d.resolution.as_ref()?;
                let (icon, tone) = ui::decision_style(d.kind);
                let expired = r.answer == zyvro_core::tools::EXPIRED;
                let answer = if expired { "sans objet".to_owned() } else { r.label.clone() };
                Some(Done { at: r.at, icon, tone: (!expired).then_some(tone), text: format!("{} → {answer} · {}", d.title, resolver(&r.by)) })
            }));
            done.sort_by_key(|e| std::cmp::Reverse(e.at));
            done.truncate(DONE_READ);
            Data {
                turns,
                here,
                tracks: tracks(s, &agents, now),
                live,
                queued: queue(s, blocker.as_deref()),
                next_step: s
                    .policy
                    .chain_roadmap
                    .then(|| zyvro_core::roadmap::next_unstarted(&s.roadmap).map(|m| (m.id, m.title.clone())))
                    .flatten(),
                limits,
                today: s.costs.since(now, 1),
                week: s.costs.since(now, 7),
                delivered,
                knowledge,
                map,
                total: s.costs.total,
                done: group_done(done),
            }
        });

        let working = data.live.len();
        let waiting = data.turns.len() + data.here.len();
        let queued = data.queued.len();
        let summary = if working + waiting + queued == 0 && !paused {
            "Tout est calme : personne à l’établi, rien ne t’attend.".to_owned()
        } else {
            let mut parts = Vec::new();
            if paused {
                parts.push("Agents suspendus".to_owned());
            }
            parts.push(match working {
                0 => "Personne à l’établi".to_owned(),
                n => format!("{} au travail", ui::plural(n, "agent")),
            });
            if waiting > 0 {
                parts.push(format!("{} {}", ui::plural(waiting, "décision"), if waiting > 1 { "t’attendent" } else { "t’attend" }));
            }
            if queued > 0 {
                parts.push(format!("{} en file", ui::plural(queued, "tâche")));
            }
            parts.join(" · ")
        };
        let toggle = if paused {
            ui::button_icon("agents-toggle", IconName::Play, "Reprendre les agents", ButtonKind::Primary, false)
        } else {
            ui::button_icon("agents-toggle", IconName::Pause, "Suspendre", ButtonKind::Secondary, false)
                .tooltip(ui::tooltip("Ceux qui travaillent finissent leur tâche ; aucun autre ne part, même après un redémarrage."))
        }
        .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAgents, w, cx)));
        // Tout arrêter : les agents au travail aussi, tout de suite.
        let working = !self.agents.agents().is_empty();
        let toggle = div().flex().items_center().gap(u(sp::S4)).when(working, |d| {
            d.child(
                ui::button("agents-stop-all", "Tout arrêter", ButtonKind::Ghost, None, false)
                    .tooltip(ui::tooltip("Suspend les lancements et arrête tout de suite les agents au travail ; leurs tâches reprennent quand tu reprends."))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agents.stop_everything();
                        this.notify("Tout est arrêté", "Les agents sont suspendus ; « Reprendre les agents » relance leurs tâches là où elles en étaient.", cx);
                    })),
            )
        }).child(toggle);

        let mut page: Vec<AnyElement> = Vec::new();
        if let Some(away) = self.away.clone().filter(|a| a.root == self.engine.root()) {
            page.push(self.away_section(&away, offset, cx));
        }
        page.push(self.turn_section(data.turns, &data.here, now, cx));
        page.push(bench_section(data.live, now, offset, cx));
        page.push(if data.tracks.is_empty() {
            section("La dernière heure", None, None, quiet(IconName::Clock, "Aucun agent n’a travaillé dans la dernière heure.")).into_any_element()
        } else {
            section("La dernière heure", None, Some("Une piste par agent en parallèle ; survole un bloc".into()), timeline(&data.tracks)).into_any_element()
        });
        page.push(queue_section(data.queued, data.next_step, cx));
        page.push(consumption(&data.limits, &data.today, &data.week, now));
        page.push(long_run(data.delivered, data.knowledge, data.map, data.total));
        page.push(self.branch_section(cx));
        page.push(done_section(data.done, now, offset));

        Page::new(div().flex().flex_col().gap(u(sp::S11)).children(page)).summary(summary).action(toggle)
    }

    /// « Pendant ton absence » : ce qui s'est passé depuis que tu as quitté ce
    /// projet des yeux ; un clic mène au fil, « Vu » le referme.
    fn away_section(&self, away: &crate::workspace::Away, offset: i32, cx: &mut Context<Self>) -> AnyElement {
        let rates = self.agents.rates();
        let r = self.engine.read(|s| zyvro_core::report::report(s, away.since, away.until, &rates));
        let intent_of_task = |t: TaskId| self.engine.read(|s| s.tasks.get(&t).map(|t| t.intent));
        let intent_of_decision = |d: DecisionId| self.engine.read(|s| s.decisions.get(&d).and_then(|d| s.intent_of(d)));
        // (icône, teinte, texte, intention où mener)
        let mut rows: Vec<(IconName, Option<Tone>, String, Option<IntentId>)> = Vec::new();
        rows.extend(r.delivered.iter().map(|(i, t)| (IconName::Check, Some(Tone::Success), format!("Livrée, à valider : {t}"), Some(*i))));
        rows.extend(r.reached.iter().map(|(m, t)| (IconName::Flag, Some(Tone::Success), format!("Jalon atteint : {m} · {t}"), None)));
        let merged = r.merged.len();
        rows.extend(r.merged.iter().take(AWAY_ROWS).map(|(t, title, i)| (IconName::Merge, None, format!("{t} fusionnée : {title}"), Some(*i))));
        if merged > AWAY_ROWS {
            rows.push((IconName::Merge, None, format!("Et {} autres tâches fusionnées.", merged - AWAY_ROWS), None));
        }
        rows.extend(r.pushed.iter().map(|(i, text)| (IconName::Branch, None, format!("{i} : {text}"), Some(*i))));
        rows.extend(r.stopped.iter().map(|(d, kind, title)| {
            let (icon, tone) = ui::decision_style(*kind);
            let task = self.engine.read(|s| s.decisions.get(d).and_then(|d| d.task));
            (icon, Some(tone), title.clone(), intent_of_decision(*d).or_else(|| task.and_then(intent_of_task)))
        }));
        if r.runs > 0 {
            let costly = r.costliest.iter().map(|(_, t, share)| format!("{t} ({})", zyvro_core::quota::format_percent(share.claude))).collect::<Vec<_>>().join(", ");
            let text = format!(
                "{} {} : {}{}",
                r.runs,
                if r.runs > 1 { "lancements d’agents" } else { "lancement d’agent" },
                r.spent.label(&rates),
                if costly.is_empty() { String::new() } else { format!(". Surtout {costly}") }
            );
            rows.push((IconName::Coins, None, text, None));
        }
        if r.waiting > 0 {
            rows.push((IconName::Inbox, Some(Tone::Attention), format!("{} {} : « Ton tour », juste dessous.", ui::plural(r.waiting, "décision"), if r.waiting > 1 { "t’attendent" } else { "t’attend" }), None));
        }
        if !r.notices.is_empty() {
            rows.push((IconName::Sparkle, None, format!("{} {} : « Ce qu’Atlas Editor a fait seul », plus bas.", r.notices.len(), if r.notices.len() > 1 { "choses faites seul" } else { "chose faite seul" }), None));
        }
        let list = div().flex().flex_col().children(rows.into_iter().enumerate().map(|(n, (icon, tone, text, intent))| {
            let color: Rgba = tone.map_or(theme::text_tertiary(), Tone::text);
            div()
                .id(ElementId::Name(format!("away-{n}").into()))
                .flex()
                .items_start()
                .gap(u(sp::S5))
                .px(u(sp::S5))
                .py(u(sp::S4))
                .rounded(u(radius::MD))
                .text_size(u(text::SM))
                .line_height(relative(leading::NORMAL))
                .when_some(intent, |d, id| {
                    d.cursor_pointer().hover(|s| s.bg(theme::bg_hover())).on_click(cx.listener(move |this, _, w, cx| this.select_intent(id, w, cx)))
                })
                .child(div().flex().flex_none().items_center().h(u(text::SM * leading::NORMAL)).child(ui::icon(icon, 14., color)))
                .child(div().flex_1().min_w_0().text_color(theme::text_secondary()).child(text))
                .into_any_element()
        }));
        let head = div()
            .flex()
            .items_center()
            .gap(u(sp::S5))
            .px(u(sp::S5))
            .pb(u(sp::S3))
            .child(div().flex_1().min_w_0().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(r.headline()))
            .child(ui::button("away-seen", "Vu", ButtonKind::Secondary, None, true).on_click(cx.listener(|this, _, _, cx| this.dismiss_away(cx))));
        let aside = format!("de {} à {}", clock(away.since, offset), clock(away.until, offset));
        section("Pendant ton absence", Some(Tone::Accent), Some(aside.into()), ui::card().flex().flex_col().p(u(sp::S5)).child(head).child(list)).into_any_element()
    }

    /// « Ton tour » : les décisions ouvertes de tout le projet. Celles d'un
    /// fil y mènent ; celles du projet se tranchent ici.
    fn turn_section(&self, turns: Vec<Turn>, here: &[Decision], now: u64, cx: &mut Context<Self>) -> AnyElement {
        let n = turns.len() + here.len();
        let first_here = here.first().map(|d| d.id);
        let body = if n == 0 {
            quiet(IconName::Check, "Rien ne t’attend. Quand un agent a besoin de toi, sa question arrive ici et dans son fil.").into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S4))
                .children(here.iter().map(|d| self.decision_card(d, None, first_here == Some(d.id), now, cx)))
                .children(turns.into_iter().map(|t| turn_row(t, now, cx)))
                .into_any_element()
        };
        section(
            "Ton tour",
            (n > 0).then_some(Tone::Attention),
            (n > 0).then(|| SharedString::from(format!("{} {}", ui::plural(n, "décision"), if n > 1 { "ouvertes" } else { "ouverte" }))),
            body,
        )
        .into_any_element()
    }

    /// Ta branche suit celle d'Atlas Editor quand ton dossier est propre.
    fn branch_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let branch = self.snapshot.branch.clone().unwrap_or_else(|| "Ta branche".to_owned());
        let (text_main, tone, button) = match self.agents.main_follow() {
            None | Some(git::Follow::UpToDate) | Some(git::Follow::Advanced(_)) => (format!("{branch} a tout le travail d’Atlas Editor."), Some(Tone::Success), false),
            Some(git::Follow::Dirty(n)) => (
                format!("{} d’Atlas Editor attendent : ton dossier a des modifications non commitées. {branch} suivra dès qu’il sera propre.", ui::plural(n as usize, "commit")),
                Some(Tone::Attention),
                true,
            ),
            Some(git::Follow::Diverged(_)) => (format!("Tu as commité sur {branch} : Atlas Editor intègre ton travail à sa branche, puis {branch} la suit."), None, true),
            Some(git::Follow::Detached) => {
                ("Ton dossier n’est sur aucune de tes branches : la branche d’Atlas Editor attend que tu reviennes sur la tienne.".to_owned(), Some(Tone::Attention), false)
            }
            Some(git::Follow::Failed(e)) => (format!("{branch} n’a pas pu suivre la branche d’Atlas Editor : {e}"), Some(Tone::Danger), true),
        };
        let card = ui::card()
            .flex()
            .items_center()
            .gap(u(sp::S6))
            .px(u(sp::S7))
            .py(u(sp::S6))
            .child(ui::tile(IconName::Branch, size::CONTROL, 16., tone))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(u(text::BASE)).line_height(relative(leading::NORMAL)).child(text_main))
                    .child(ui::meta("Atlas Editor fusionne et vérifie sur sa branche zyvro/integration, dans son propre dossier ; la tienne suit quand ton dossier est propre.")),
            )
            .when(button, |c| {
                c.child(ui::button("follow-now", "Suivre maintenant", ButtonKind::Secondary, None, true).on_click(cx.listener(|this, _, _, cx| {
                    this.agents.follow_now();
                    this.notify("Branche du projet", "Atlas Editor essaie de la faire suivre maintenant.", cx);
                })))
            });
        section("Ta branche", None, None, card).into_any_element()
    }
}

/// Ce que lit l'écran, en une fois.
struct Data {
    turns: Vec<Turn>,
    here: Vec<Decision>,
    tracks: Vec<Track>,
    live: Vec<(AgentInfo, Option<IntentId>, String)>,
    queued: Vec<Queued>,
    /// La prochaine étape qu'Atlas Editor ouvrira seul (réglage « Enchaîner la feuille de route »).
    next_step: Option<(zyvro_core::ids::MilestoneId, String)>,
    limits: Vec<zyvro_core::cost::UsageLimit>,
    today: Totals,
    week: Totals,
    delivered: usize,
    knowledge: usize,
    map: Option<(u32, usize)>,
    total: Totals,
    done: Vec<DoneGroup>,
}

/// Une décision d'un fil : son genre, sa question, l'intention où elle attend.
fn turn_row(t: Turn, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let (icon, tone) = ui::decision_style(t.kind);
    let intent = t.intent;
    ui::card_interactive(SharedString::from(format!("turn-{}", t.id)), false)
        .group(ui::HOVER)
        .flex()
        .items_center()
        .gap(u(sp::S6))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
        .child(ui::tile(icon, size::CONTROL, 16., Some(tone)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S1))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .text_size(u(text::XS))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(tone.text()).child(t.kind.label().to_uppercase()))
                        .child(div().text_color(theme::text_disabled()).child("·"))
                        .child(div().text_color(theme::text_tertiary()).child(ui::ago(t.at, now))),
                )
                .child(div().truncate().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(t.title))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .min_w_0()
                        .text_size(u(text::SM))
                        .text_color(theme::text_tertiary())
                        .child(div().flex_none().child("Dans"))
                        .child(div().min_w_0().truncate().text_color(theme::text_secondary()).child(t.intent_title))
                        .when_some(t.task, |d, task| d.child(ui::mono(task.to_string()).flex_none())),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(sp::S2))
                .text_size(u(text::SM))
                .text_color(theme::text_tertiary())
                .group_hover(ui::HOVER, |s| s.text_color(theme::text_primary()))
                .child("Ouvrir le fil")
                .child(ui::icon_hover(IconName::ChevronRight, 14., theme::text_tertiary(), theme::text_primary())),
        )
        .into_any_element()
}

/// La marque d'un agent : une tuile teintée de son identité, le logo de son fournisseur.
fn agent_mark(who: Identity) -> Div {
    div().flex().flex_none().items_center().justify_center().size(u(MARK)).rounded(u(radius::MD)).bg(who.bg()).child(ui::provider_logo(who, 17.))
}

/// Qui c'est, en clair, et son fournisseur.
fn agent_identity(kind: AgentKind, provider: Provider) -> (&'static str, Identity) {
    match kind {
        AgentKind::Manager if provider == Provider::Claude => ("Manager · Claude", Identity::Claude),
        AgentKind::Manager => ("Manager · Codex", Identity::Gpt),
        AgentKind::Session => ("Session Claude", Identity::Claude),
        AgentKind::Reviewer if provider == Provider::Claude => ("Relecture Claude", Identity::Claude),
        AgentKind::Reviewer => ("Relecture Codex", Identity::Gpt),
    }
}

/// « À l'établi » : une carte compacte par agent au travail.
fn bench_section(live: Vec<(AgentInfo, Option<IntentId>, String)>, now: u64, offset: i32, cx: &mut Context<Workspace>) -> AnyElement {
    let sessions = live.iter().filter(|(a, ..)| a.kind == AgentKind::Session).count();
    let others = live.len() - sessions;
    let aside = match (sessions, others) {
        (0, 0) => None,
        (s, 0) => Some(ui::plural(s, "session")),
        (0, o) => Some(ui::plural(o, "agent")),
        (s, o) => Some(format!("{} · {}", ui::plural(s, "session"), ui::plural(o, "agent"))),
    };
    let body = if live.is_empty() {
        quiet(IconName::Agents, "Personne à l’établi. Une session s’y installe dès qu’une tâche part ; tu la suivras ici en direct.").into_any_element()
    } else {
        div().flex().flex_wrap().gap(u(sp::S6)).children(live.into_iter().map(|(a, intent, about)| bench_card(a, intent, about, now, offset, cx))).into_any_element()
    };
    section("À l’établi", None, aside.map(SharedString::from), body).into_any_element()
}

fn bench_card(a: AgentInfo, intent: Option<IntentId>, about: String, now: u64, offset: i32, cx: &mut Context<Workspace>) -> AnyElement {
    let (name, who) = agent_identity(a.kind, a.provider);
    let task = a.target.parse::<TaskId>().ok();
    let shown: Vec<_> = a.steps.iter().rev().take(STEPS_SHOWN).cloned().collect::<Vec<_>>().into_iter().rev().collect();
    let last = shown.len().saturating_sub(1);
    let id = a.name.clone();
    ui::card()
        .id(SharedString::from(format!("bench-{id}")))
        .flex()
        .flex_col()
        .gap(u(sp::S6))
        .flex_1()
        .min_w(u(BENCH_MIN_W))
        .px(u(sp::S7))
        .py(u(sp::S7))
        .shadow(theme::shadow(2))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(if task.is_some() { "Ouvrir son fil et sa revue" } else { "Ouvrir son fil" }))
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
                .gap(u(sp::S5))
                .child(agent_mark(who))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(u(text::BASE)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(name))
                        .child(div().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(format!("{} · {}", a.target, a.title)))
                        .when_some(a.choice.clone(), |d, c| d.child(div().truncate().text_size(u(text::XS)).text_color(theme::text_disabled()).child(c))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_end()
                        .gap(u(sp::S1))
                        .child(
                            div()
                                .font_family(theme::font_mono())
                                .text_size(u(text::BASE))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(relative(leading::TIGHT))
                                .child(stopwatch(now.saturating_sub(a.started_at))),
                        )
                        .child(div().text_size(u(text::XS)).text_color(theme::text_disabled()).child("durée")),
                )
                .when_some(task, |d, task| d.child(crate::progress::stop_button(0, task, cx))),
        )
        .child(if shown.is_empty() {
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .text_size(u(text::SM))
                .text_color(theme::text_tertiary())
                .child(ui::running_dot(SharedString::from(format!("bench-dot-{id}")), true))
                .child("Démarre…")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .children(shown.into_iter().enumerate().map(|(i, s)| {
                    let current = i == last;
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .text_size(u(text::SM))
                        .child(div().flex().flex_none().items_center().justify_center().size(u(12.)).child(if current {
                            ui::running_dot(SharedString::from(format!("bench-step-{id}")), true).into_any_element()
                        } else {
                            div().size(u(5.)).rounded_full().bg(theme::text_disabled()).into_any_element()
                        }))
                        .child(div().flex_1().min_w_0().truncate().text_color(if current { theme::text_primary() } else { theme::text_tertiary() }).child(s.text))
                        .child(div().flex_none().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(theme::text_disabled()).child(clock(s.at, offset)))
                }))
                .into_any_element()
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S4))
                .text_size(u(text::XS))
                .text_color(theme::text_tertiary())
                .child(div().flex_none().font_features(theme::tabular()).child(format!("{} jetons", format_tokens(a.tokens))))
                .when(!about.is_empty() && a.kind != AgentKind::Manager, |d| d.child(div().text_color(theme::text_disabled()).child("·")).child(div().min_w_0().truncate().child(about))),
        )
        .into_any_element()
}

/// La frise d'une heure : graduations, pistes douces en creux, un bloc
/// arrondi par passage, aux couleurs de qui travaillait.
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
                .gap(u(sp::S4))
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
        .text_color(theme::text_disabled())
        .font_features(theme::tabular())
        .children(TICKS.map(|(f, t)| div().absolute().top_0().left(relative(f)).pl(u(sp::S2)).whitespace_nowrap().child(t)))
        .child(div().absolute().top_0().right_0().pr(u(sp::S4)).whitespace_nowrap().text_color(Tone::Running.text()).child("maintenant"));
    let lanes = tracks.iter().enumerate().map(|(i, t)| {
        div().relative().h(u(TRACK_H)).rounded(u(radius::SM)).bg(theme::bg_inset()).children(t.blocks.iter().enumerate().map(|(j, b)| block(i, j, t, b)))
    });
    let plot = div()
        .relative()
        .flex()
        .flex_col()
        .gap(u(sp::S3))
        .flex_1()
        .min_w_0()
        .child(axis)
        .children(lanes)
        // Les lignes de grille et le trait « maintenant », par-dessus les pistes.
        .children(TICKS.iter().skip(1).map(|(f, _)| div().absolute().top(u(AXIS_H)).bottom_0().left(relative(*f)).w(u(HAIRLINE)).bg(theme::edge_light())))
        .child(div().absolute().top(u(AXIS_H)).bottom_0().right_0().w(u(NOW_LINE)).rounded_full().bg(Tone::Running.solid()));
    ui::card().flex().gap(u(sp::S6)).px(u(sp::S8)).py(u(sp::S7)).child(labels).child(plot)
}

/// Un passage sur une piste : libellé tronqué, infobulle, pulsation s'il tourne.
fn block(i: usize, j: usize, t: &Track, b: &Block) -> AnyElement {
    let who = t.who;
    let (bg, fg) = if b.failed { (Tone::Danger.subtle(), Tone::Danger.text()) } else { (who.bg(), who.fg()) };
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
        .top(u(sp::S1))
        .bottom(u(sp::S1))
        .left(relative(b.from))
        .w(relative((b.to - b.from).max(MIN_BLOCK)))
        .flex()
        .items_center()
        .px(u(sp::S3))
        .rounded(u(radius::XS))
        .bg(bg)
        .when(b.live, |d| d.border_1().border_color(fg))
        .overflow_hidden()
        .text_size(u(text::XXS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(|s| s.bg(theme::bg_active()))
        .tooltip(ui::tooltip(tip))
        .child(div().min_w_0().truncate().child(b.label.clone()));
    if b.live { ui::pulse(ElementId::Name(format!("{id}-pulse").into()), el).into_any_element() } else { el.into_any_element() }
}

/// « File d'attente » : ce qui attend son tour, et pourquoi.
fn queue_section(queued: Vec<Queued>, next_step: Option<(zyvro_core::ids::MilestoneId, String)>, cx: &mut Context<Workspace>) -> AnyElement {
    let n = queued.len();
    let body = if queued.is_empty() {
        quiet(IconName::Inbox, "La file est vide : chaque tâche prête part dès qu’une session se libère.").into_any_element()
    } else {
        ui::card().flex().flex_col().p(u(sp::S3)).children(queued.into_iter().enumerate().map(|(i, q)| queue_row(i, q, cx))).into_any_element()
    };
    // Ce qui viendra ensuite, de la feuille de route, quand plus rien ne sera en cours.
    let next = next_step.map(|(id, title)| {
        div()
            .id("queue-next-step")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, w, cx| this.run(crate::actions::go(zyvro_core::Destination::Roadmap), w, cx)))
            .child(quiet(IconName::Flag, format!("Ensuite, de la feuille de route : le jalon {id} · {title}. Atlas Editor ouvrira son intention quand plus rien ne sera en cours.")))
    });
    let body = div().flex().flex_col().gap(u(sp::S4)).child(body).children(next);
    section("File d’attente", None, (n > 0).then(|| SharedString::from(ui::plural(n, "tâche"))), body).into_any_element()
}

fn queue_row(i: usize, q: Queued, cx: &mut Context<Workspace>) -> AnyElement {
    let (intent, task) = (q.intent, q.task);
    div()
        .id(SharedString::from(format!("queued-{task}")))
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .min_h(u(size::ROW_TALL))
        .px(u(sp::S5))
        .rounded(u(radius::MD))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(u(20.))
                .rounded(u(radius::SM))
                .bg(theme::bg_hover())
                .text_size(u(text::XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_tertiary())
                .child((i + 1).to_string()),
        )
        .child(div().flex_none().child(ui::copy_id("queued-id", task.to_string())))
        .child(div().flex_1().min_w_0().truncate().text_size(u(text::CONTROL)).child(q.title))
        .child(
            div()
                .id(SharedString::from(format!("queued-why-{task}")))
                .flex()
                .items_center()
                .gap(u(sp::S3))
                .min_w_0()
                .max_w(relative(0.45))
                .text_size(u(text::XS))
                .text_color(theme::text_tertiary())
                .tooltip(ui::tooltip(q.why.clone()))
                .child(ui::icon(IconName::Clock, 12., theme::text_disabled()))
                .child(div().min_w_0().truncate().child(q.why)),
        )
        .into_any_element()
}

/// « Consommation » : les jauges des abonnements et les jetons du jour.
fn consumption(limits: &[zyvro_core::cost::UsageLimit], today: &Totals, week: &Totals, now: u64) -> AnyElement {
    let who = |p: Provider, n: u64| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S2))
            .child(div().flex_none().size(u(7.)).rounded_full().bg(provider_ink(p)))
            .child(format!("{} {}", p.label(), format_tokens(n)))
    };
    let tokens = |value: String, label: &str, t: &Totals| {
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S2))
            .flex_none()
            .child(ui::display(value, text::XL).whitespace_nowrap())
            .child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child(label.to_owned()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(sp::S5))
                    .text_size(u(text::XS))
                    .font_features(theme::tabular())
                    .text_color(theme::text_tertiary())
                    .child(who(Provider::Claude, t.claude_tokens))
                    .child(who(Provider::Codex, t.codex_tokens)),
            )
    };
    let card = ui::card()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(u(sp::S11))
        .gap_y(u(sp::S8))
        .px(u(sp::S9))
        .py(u(sp::S8))
        .children(limits.iter().map(|l| limit_meter(l, now, None).flex_1().min_w(u(CELL_MIN_W))))
        .when(limits.is_empty(), |d| d.child(div().flex_1().min_w(u(CELL_MIN_W)).child(ui::meta("Les limites des abonnements s’afficheront au premier lancement d’un agent."))))
        .child(tokens(format_tokens(today.tokens.billable()), "jetons aujourd’hui", today))
        .child(tokens(format_tokens(week.tokens.billable()), "sur 7 jours", week));
    section("Consommation", None, Some("Le détail par jour et par tâche est dans Coûts".into()), card).into_any_element()
}

/// « Le projet sur la durée » : des chiffres clés.
fn long_run(delivered: usize, knowledge: usize, map: Option<(u32, usize)>, total: Totals) -> AnyElement {
    let several = |n: usize, one: &str, many: &str| if n > 1 { many.to_owned() } else { one.to_owned() };
    let (map_value, map_label, map_detail) = map.map_or_else(
        || ("—".to_owned(), "carte du projet".to_owned(), "Pas encore écrite".to_owned()),
        |(v, fill)| (v.to_string(), several(v as usize, "version de la carte", "versions de la carte"), format!("Remplie à {fill} %")),
    );
    section(
        "Le projet sur la durée",
        None,
        None,
        figures([
            big_figure(delivered.to_string(), several(delivered, "intention livrée", "intentions livrées"), None),
            big_figure(knowledge.to_string(), several(knowledge, "entrée de savoir", "entrées de savoir"), None),
            big_figure(map_value, map_label, Some(map_detail.into())),
            big_figure(
                total.runs.to_string(),
                several(total.runs as usize, "lancement d’agent", "lancements d’agents"),
                Some(format!("{} jetons en tout", format_tokens(total.tokens.billable())).into()),
            ),
        ]),
    )
    .into_any_element()
}

/// « Ce qu'Atlas Editor a fait seul » : les événements semblables qui se suivent
/// tiennent en une ligne (« main a suivi la branche d'Atlas Editor · 8 fois depuis 14 h »).
fn done_section(groups: Vec<DoneGroup>, now: u64, offset: i32) -> AnyElement {
    let more = groups.len().saturating_sub(DONE_SHOWN);
    let body = if groups.is_empty() {
        quiet(IconName::Sparkle, "Rien pour l’instant : ce qu’Atlas Editor décide seul (vérifications adoptées, pause d’un abonnement, branche suivie…) s’inscrit ici.")
            .into_any_element()
    } else {
        ui::card()
            .flex()
            .flex_col()
            .p(u(sp::S3))
            .children(groups.into_iter().take(DONE_SHOWN).enumerate().map(|(i, g)| done_row(i, g, now, offset)))
            .when(more > 0, |d| d.child(div().px(u(sp::S5)).py(u(sp::S4)).child(ui::meta(format!("Et {more} plus {}.", ui::plural_word(more, "ancien"))))))
            .into_any_element()
    };
    section("Ce qu’Atlas Editor a fait seul", None, None, body).into_any_element()
}

fn done_row(i: usize, g: DoneGroup, now: u64, offset: i32) -> AnyElement {
    let n = g.items.len();
    let color: Rgba = g.tone.map_or(theme::text_tertiary(), Tone::text);
    let long = g.text.chars().count() > LONG_EVENT;
    let tip = (n > 1).then(|| g.items.iter().take(8).map(|(at, t)| format!("{} · {t}", clock(*at, offset))).collect::<Vec<_>>().join("\n"));
    div()
        .id(ElementId::Name(format!("done-{i}").into()))
        .flex()
        .items_start()
        .gap(u(sp::S5))
        .px(u(sp::S5))
        .py(u(sp::S4))
        .rounded(u(radius::MD))
        .hover(|s| s.bg(theme::bg_hover()))
        .when_some(tip, |d, t| d.tooltip(ui::tooltip(t)))
        .child(div().flex().flex_none().items_center().h(u(text::SM * leading::NORMAL)).child(ui::icon(g.icon, 14., color)))
        .child(
            div()
                .flex()
                // Un texte long passe sous son compte, un court le garde à côté.
                .when(long, |d| d.flex_col().gap(u(sp::S2)))
                .when(!long, |d| d.items_baseline().gap_x(u(sp::S4)))
                .flex_1()
                .min_w_0()
                .text_size(u(text::SM))
                .line_height(relative(leading::NORMAL))
                .child(div().min_w_0().text_color(theme::text_secondary()).child(g.text))
                .when(n > 1, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(u(sp::S4))
                            .child(
                                div()
                                    .px(u(sp::S3))
                                    .rounded_full()
                                    .bg(theme::bg_hover())
                                    .text_size(u(text::XS))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(format!("{n} fois")),
                            )
                            .child(div().whitespace_nowrap().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(since(g.oldest, now, offset))),
                    )
                }),
        )
        .child(div().flex_none().text_size(u(text::XS)).text_color(theme::text_disabled()).whitespace_nowrap().child(ui::ago(g.latest, now)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_task_says_why_it_waits() {
        use zyvro_core::ids::TaskId;
        use zyvro_core::work::{Flag, Intent, Task};
        let mut s = ProjectState::default();
        let intent = IntentId(1);
        s.intents.insert(intent, Intent::new_for_tests(intent));
        let mut a = Task::new_for_tests(TaskId(1), intent);
        let mut b = Task::new_for_tests(TaskId(2), intent);
        b.depends_on = vec![TaskId(1)];
        s.tasks.insert(a.id, a.clone());
        s.tasks.insert(b.id, b.clone());
        assert_eq!(ready_wait(&s, &a, None), "Part dès qu’une session est libre");
        assert_eq!(ready_wait(&s, &a, Some("Claude à 96 %")), "En pause : Claude à 96 %");
        assert!(ready_wait(&s, &b, None).starts_with("Après T-1"));
        a.flag = Some(Flag::Interrupted);
        s.tasks.insert(a.id, a.clone());
        assert!(ready_wait(&s, &a, Some("Claude à 96 %")).starts_with("Arrêtée"), "son propre état passe avant la pause commune");
    }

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

    fn notice(at: u64, text: &str) -> Done {
        Done { at, icon: IconName::Info, tone: None, text: text.into() }
    }

    #[test]
    fn similar_events_in_a_row_fold_into_one_line() {
        let groups = group_done(vec![
            notice(50, "main a suivi la branche d’Atlas Editor : 2 commits de plus."),
            notice(40, "main a suivi la branche d’Atlas Editor : 12 commits de plus."),
            notice(30, "main a suivi la branche d’Atlas Editor : 2 commits de plus."),
            notice(20, "Claude à 96 % (semaine) : pause."),
            notice(10, "main a suivi la branche d’Atlas Editor : 3 commits de plus."),
        ]);
        assert_eq!(groups.len(), 3, "seuls les événements qui se suivent se regroupent");
        assert_eq!(groups[0].text, "main a suivi la branche d’Atlas Editor");
        assert_eq!((groups[0].items.len(), groups[0].latest, groups[0].oldest), (3, 50, 30));
        assert_eq!(groups[1].text, "Claude à 96 % (semaine) : pause.");
        assert_eq!(groups[2].items.len(), 1);
        // Identiques : le texte entier, sans le point final.
        assert_eq!(common_text(&["Pause levée.".into(), "Pause levée.".into()]), "Pause levée");
    }

    #[test]
    fn clocks_read_like_clocks() {
        assert_eq!(stopwatch(192_000), "3:12");
        assert_eq!(stopwatch(3_849_000), "1:04:09");
        assert_eq!(clock(14 * 3_600_000 + 5 * 60_000, 0), "14:05");
        assert_eq!(clock(23 * 3_600_000, 120), "1:00");
    }
}
