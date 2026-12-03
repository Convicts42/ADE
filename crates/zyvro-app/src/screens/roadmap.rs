//! La feuille de route : les jalons du projet, en Maintenant, Ensuite et Plus
//! tard. Un jalon est ce qu'une intention livre en entier : son objectif, son
//! périmètre, ses critères de sortie (cochés au fil des bilans) et les jalons
//! dont il dépend. Le manager en propose, que tu gardes ou écartes ; la
//! roadmap écrite dans le dépôt s'importe une fois.

use gpui_kit::base::input::{Input, InputState, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, Entity, FontWeight, SharedString, div, relative};
use zyvro_core::IconName;
use zyvro_core::ids::MilestoneId;
use zyvro_core::roadmap::{Horizon, Milestone, MilestoneStatus, Phase};
use zyvro_core::work::IntentStatus;
use zyvro_engine::engine::now_ms;

use super::{Page, empty_page, eyebrow, quiet};
use crate::actions as act;
use crate::roadmap_view::{Editor, Field};
use crate::theme::{self, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind, PillLead};
use crate::workspace::Workspace;

/// Largeur sous laquelle un champ passe à la ligne, sous ses voisins.
const FIELD_MIN_W: f32 = 240.;
/// Largeur de la jauge d'avancement d'une étape.
const METER_W: f32 = 120.;

fn eid(prefix: &str, id: MilestoneId) -> ElementId {
    ElementId::Name(format!("{prefix}-{id}").into())
}

/// Le cadre d'un champ de saisie, avec son retrait intérieur.
fn frame(focused: bool) -> Div {
    ui::input_frame(focused, false).px(u(sp::S5)).py(u(sp::S3)).line_height(relative(leading::NORMAL))
}

fn phase_tone(phase: Phase) -> Option<Tone> {
    match phase {
        Phase::Proposed => Some(Tone::Review),
        Phase::NotStarted | Phase::Blocked(_) | Phase::Dropped => None,
        Phase::Running(_) => Some(Tone::Running),
        Phase::Delivered(_) => Some(Tone::Attention),
        Phase::Resume => Some(Tone::Drift),
        Phase::Reached => Some(Tone::Success),
    }
}

fn intent_tone(status: Option<IntentStatus>) -> Option<Tone> {
    match status {
        Some(IntentStatus::Done) => Some(Tone::Success),
        Some(IntentStatus::Delivered) => Some(Tone::Attention),
        Some(IntentStatus::Open | IntentStatus::Proposed | IntentStatus::Planned) => Some(Tone::Running),
        _ => None,
    }
}

/// Une étape telle que l'écran la montre : l'étape, où elle en est, son
/// avancement en tâches, et ses intentions (titre, statut s'il est en mémoire).
struct Row {
    m: Milestone,
    phase: Phase,
    tally: (usize, usize),
    intents: Vec<(zyvro_core::ids::IntentId, String, Option<IntentStatus>)>,
}

/// Ce que l'écran a besoin de savoir d'une étape, lu une fois par image.
struct Ctx {
    now: u64,
    editing: Option<Option<MilestoneId>>,
    dropping: Option<(MilestoneId, Entity<InputState>)>,
    focused: Option<Field>,
}

impl Workspace {
    pub(crate) fn render_roadmap(&mut self, cx: &mut Context<Self>) -> Page {
        self.open_roadmap_view();
        let now = now_ms();
        let rows: Vec<Row> = self.engine.read(|s| {
            s.roadmap
                .iter()
                .map(|m| Row {
                    m: m.clone(),
                    phase: s.milestone_phase(m),
                    tally: s.milestone_tally(m),
                    intents: m
                        .intents
                        .iter()
                        .map(|id| match s.intents.get(id) {
                            Some(i) => (*id, i.title(), Some(i.status)),
                            None => (*id, s.chapters.get(id).map(|c| c.title.clone()).unwrap_or_default(), None),
                        })
                        .collect(),
                })
                .collect()
        });
        let view = self.roadmap_view.as_ref();
        let ctx = Ctx {
            now,
            editing: view.and_then(|v| v.editor.as_ref()).map(|e| e.id),
            dropping: view.and_then(|v| v.dropping.as_ref()).map(|(id, input, _)| (*id, input.clone())),
            focused: view.and_then(|v| v.focused),
        };
        let show_closed = view.is_some_and(|v| v.show_closed);
        // Pour l'éditeur : les jalons dont un jalon peut dépendre.
        let dep_choices: Vec<(MilestoneId, String)> =
            rows.iter().filter(|r| matches!(r.m.status, MilestoneStatus::Active | MilestoneStatus::Reached)).map(|r| (r.m.id, r.m.title.clone())).collect();
        let repo_files = crate::roadmap_view::repo_roadmap_files(self.engine.root());
        let import = (!repo_files.is_empty()).then(|| {
            let files = repo_files.clone();
            ui::button_icon("rm-import", IconName::File, format!("Importer {}", repo_files[0]), ButtonKind::Secondary, false)
                .tooltip(ui::tooltip("Le manager reprend la roadmap du dépôt en jalons, puis propose de supprimer les fichiers : la feuille de route d’Atlas Editor les remplace"))
                .on_click(cx.listener(move |this, _, w, cx| this.import_roadmap(files.clone(), w, cx)))
        });
        let new_horizon = view.and_then(|v| v.editor.as_ref()).filter(|e| e.id.is_none()).map(|e| e.opened_in);

        let active = rows.iter().filter(|r| r.m.status == MilestoneStatus::Active).count();
        let reached = rows.iter().filter(|r| r.m.status == MilestoneStatus::Reached).count();
        let summary = if rows.is_empty() {
            "Les jalons du projet : chacun est ce qu’une intention livre en entier, jusqu’à ses critères de sortie.".to_owned()
        } else {
            format!(
                "{} devant toi, {} atteint{} : lancer un jalon en fait une intention que le manager mène jusqu’à ses critères de sortie.",
                ui::plural(active, "jalon"),
                reached,
                if reached > 1 { "s" } else { "" }
            )
        };
        let add = ui::button_icon("rm-add", IconName::Plus, "Ajouter un jalon", ButtonKind::Primary, false)
            .on_click(cx.listener(|this, _, w, cx| this.edit_milestone(None, Horizon::Now, w, cx)));

        if rows.is_empty() && self.roadmap_view.as_ref().is_none_or(|v| v.editor.is_none()) {
            let body = div()
                .flex()
                .flex_col()
                .gap(u(sp::S7))
                .child(empty_page(
                    IconName::Flag,
                    "Pas encore de feuille de route",
                    "Écris les jalons du projet : ce que chaque intention livrera en entier, avec ses critères de sortie et ce dont il dépend. Lancé, un jalon devient une intention que le manager mène jusqu’au bout. Il peut aussi t’en proposer d’après le dépôt, ou reprendre la roadmap qui y est écrite.",
                ))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .gap(u(sp::S4))
                        .child(
                            ui::button_icon("rm-empty-add", IconName::Plus, "Ajouter un jalon", ButtonKind::Primary, false)
                                .on_click(cx.listener(|this, _, w, cx| this.edit_milestone(None, Horizon::Now, w, cx))),
                        )
                        .children(import)
                        .child(
                            ui::button_icon("rm-ask", IconName::Sparkle, "Demander au manager", ButtonKind::Secondary, false)
                                .on_click(cx.listener(|this, _, w, cx| this.ask_manager_for_roadmap(w, cx))),
                        ),
                );
            return Page::new(body).summary(summary).action(add);
        }

        let editor = self.roadmap_view.as_ref().and_then(|v| v.editor.as_ref());
        let proposed: Vec<&Row> = rows.iter().filter(|r| r.m.status == MilestoneStatus::Proposed).collect();
        // Les propositions écartées sans avoir servi disparaissent : jetées, pas archivées.
        let closed: Vec<&Row> = rows.iter().filter(|r| r.m.status == MilestoneStatus::Reached || (r.m.status == MilestoneStatus::Dropped && !r.m.intents.is_empty())).collect();

        let mut body = div()
            .id("roadmap")
            .key_context("RoadmapView")
            .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_roadmap_form(w, cx)))
            .flex()
            .flex_col()
            .gap(u(sp::S11));
        if let Some(card) = self.autopilot_card(cx) {
            body = body.child(card);
        }

        if !proposed.is_empty() {
            let cards: Vec<AnyElement> = proposed.iter().map(|r| self.milestone_card(r, &ctx, editor, &dep_choices, cx)).collect();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S5))
                    .child(eyebrow("Proposés par le manager", Some(Tone::Review), Some("garde-les ou écarte-les".into())))
                    .children(cards),
            );
        }

        for horizon in Horizon::ALL {
            let items: Vec<&Row> = rows.iter().filter(|r| r.m.horizon == horizon && r.m.status == MilestoneStatus::Active).collect();
            let hint: SharedString = match horizon {
                Horizon::Now => "ce sur quoi on travaille".into(),
                Horizon::Next => "ce qui vient après".into(),
                Horizon::Later => "sans engagement".into(),
            };
            let mut list = div().flex().flex_col().gap(u(sp::S5)).child(eyebrow(horizon.label(), None, Some(if items.is_empty() {
                hint
            } else {
                format!("{} · {hint}", ui::plural(items.len(), "jalon")).into()
            })));
            if new_horizon == Some(horizon)
                && let Some(e) = editor
            {
                list = list.child(editor_card(e, ctx.focused, &dep_choices, cx));
            }
            if items.is_empty() && new_horizon != Some(horizon) {
                list = list.child(quiet(IconName::Flag, match horizon {
                    Horizon::Now => "Rien en « Maintenant » : monte un jalon d’Ensuite, ou ajoute celui sur lequel travailler.",
                    Horizon::Next => "Rien pour la suite pour l’instant.",
                    Horizon::Later => "Rien de plus lointain pour l’instant.",
                }));
            }
            let count = items.len();
            for (n, r) in items.into_iter().enumerate() {
                list = list.child(self.milestone_card_at(r, &ctx, editor, &dep_choices, (n, count), cx));
            }
            if new_horizon != Some(horizon) {
                list = list.child(
                    div().flex().child(
                        ui::button_icon(SharedString::from(format!("rm-add-{horizon:?}")), IconName::Plus, format!("Ajouter en « {} »", horizon.label()), ButtonKind::Ghost, true)
                            .on_click(cx.listener(move |this, _, w, cx| this.edit_milestone(None, horizon, w, cx))),
                    ),
                );
            }
            body = body.child(list);
        }

        if !closed.is_empty() {
            let title = format!("Atteints ({})", closed.len());
            let mut section = div()
                .flex()
                .flex_col()
                .gap(u(sp::S5))
                .child(div().flex().ml(u(-sp::S6)).child(ui::disclosure("rm-closed", title, show_closed).on_click(cx.listener(|this, _, _, cx| this.toggle_closed_milestones(cx)))));
            if show_closed {
                // Les plus récemment closes d'abord.
                let mut sorted = closed;
                sorted.sort_by_key(|r| std::cmp::Reverse(r.m.closed.as_ref().map_or(0, |c| c.at)));
                for r in sorted {
                    section = section.child(self.milestone_card(r, &ctx, editor, &dep_choices, cx));
                }
            }
            body = body.child(section);
        }

        let page = Page::new(body).summary(summary);
        let page = match import {
            Some(i) => page.action(i),
            None => page,
        };
        let page = page.action(
            ui::button_icon("rm-suggest", IconName::Sparkle, "Proposer la suite", ButtonKind::Secondary, false)
                .tooltip(ui::tooltip("Le manager propose les prochains jalons d’après le dépôt et ce qui est livré ; tu les gardes ou les écartes"))
                .on_click(cx.listener(|this, _, w, cx| this.ask_manager_for_roadmap(w, cx))),
        );
        let piloting = self.engine.read(|s| s.autopilot.is_some());
        let form_open = self.roadmap_view.as_ref().is_some_and(|v| v.pilot_form.is_some());
        let page = if piloting || form_open {
            page
        } else {
            page.action(
                ui::button_icon("rm-pilot", IconName::Play, "Pilote automatique", ButtonKind::Secondary, false)
                    .tooltip(ui::tooltip("Mène les jalons de « Maintenant » l’un après l’autre pendant ton absence, dans un budget"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_pilot_form(Some((15, None)), cx))),
            )
        };
        page.action(add)
    }

    /// Le pilote automatique : en cours (où il en est, l'arrêter), ou à
    /// préparer (budget, heure d'arrêt).
    fn autopilot_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use zyvro_core::autopilot::{BUDGET_CHOICES, STOP_HOURS};
        let rates = self.agents.rates();
        let running = self.engine.read(|s| s.autopilot.map(|p| (p, p.spent(s, &rates))));
        let form = self.roadmap_view.as_ref().and_then(|v| v.pilot_form);
        let offset = zyvro_engine::engine::local_offset_minutes();
        let frame = |tone: Tone| {
            div().flex().flex_col().gap(u(sp::S5)).p(u(sp::S7)).rounded(u(radius::LG)).border_1().border_color(tone.border()).bg(tone.subtle())
        };
        if let Some((pilot, spent)) = running {
            let until = pilot.until.map_or_else(String::new, |u| format!(" · jusqu’à {}", zyvro_core::text::format_moment(u, now_ms(), offset)));
            let head = div()
                .flex()
                .items_center()
                .gap(u(sp::S5))
                .child(ui::icon(IconName::Play, 16., Tone::Accent.solid()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(u(text::MD))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Pilote automatique · {} sur {} % de ta semaine Claude{until}", zyvro_core::quota::format_percent(spent.claude), pilot.budget)),
                )
                .child(ui::button("rm-pilot-stop", "Arrêter", ButtonKind::Danger, None, true).on_click(cx.listener(|this, _, _, cx| this.stop_autopilot(cx))));
            let text = "Il ouvre le jalon suivant de « Maintenant » quand rien n’est en cours, lance son plan s’il tient sous le plafond de l’intention, et passe au suivant dès qu’une livraison remplit ses critères. Il ne valide rien à ta place : les livraisons t’attendent. Il s’arrête à son budget, à l’heure dite, ou quand plus rien n’est prêt.";
            return Some(frame(Tone::Accent).child(head).child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).line_height(relative(leading::NORMAL)).child(text)).into_any_element());
        }
        let (budget, stop) = form?;
        let idle = self.engine.read(|s| (!zyvro_core::autopilot::has_work(s)).then(|| zyvro_core::autopilot::idle_reason(s)));
        let budgets = ui::segmented(BUDGET_CHOICES.map(|b| {
            ui::segment(SharedString::from(format!("rm-pilot-budget-{b}")), format!("{b} %"), budget == b).on_click(cx.listener(move |this, _, _, cx| this.set_pilot_form(Some((b, stop)), cx)))
        }));
        let stops = ui::segmented(std::iter::once(None).chain(STOP_HOURS.map(Some)).map(|h| {
            let label = h.map_or_else(|| "Sans heure".to_owned(), |h| format!("{h} h"));
            ui::segment(SharedString::from(format!("rm-pilot-stop-{}", h.unwrap_or(0))), label, stop == h).on_click(cx.listener(move |this, _, _, cx| this.set_pilot_form(Some((budget, h)), cx)))
        }));
        let line = |label: &str, control: Div| {
            div().flex().flex_wrap().items_center().justify_between().gap(u(sp::S5)).child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child(label.to_owned())).child(control)
        };
        Some(
            frame(Tone::Accent)
                .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).child("Pilote automatique"))
                .child(
                    div()
                        .text_size(u(text::SM))
                        .text_color(theme::text_secondary())
                        .line_height(relative(leading::NORMAL))
                        .child("Atlas Editor mène les jalons de « Maintenant » l’un après l’autre : il ouvre l’intention, lance son plan s’il tient sous son plafond, enchaîne quand une livraison remplit ses critères. Le manager ne te pose une question que si elle bloque. Tu valides les livraisons à ton retour."),
                )
                .child(line("Consommer au plus", budgets))
                .child(line("S’arrêter à", stops))
                .when_some(idle.clone(), |d, why| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S4))
                            .px(u(sp::S5))
                            .py(u(sp::S4))
                            .rounded(u(radius::MD))
                            .bg(Tone::Drift.subtle())
                            .text_size(u(text::SM))
                            .text_color(Tone::Drift.text())
                            .child(ui::icon(IconName::Alert, 14., Tone::Drift.solid()))
                            .child(div().flex_1().min_w_0().child(format!("Rien à mener pour l’instant : {why}."))),
                    )
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(u(sp::S4))
                        .child(ui::button("rm-pilot-cancel", "Annuler", ButtonKind::Ghost, None, true).on_click(cx.listener(|this, _, _, cx| this.set_pilot_form(None, cx))))
                        .when(idle.is_none(), |d| {
                            d.child(ui::button("rm-pilot-go", "Lancer le pilote", ButtonKind::Primary, None, true).on_click(cx.listener(move |this, _, _, cx| this.start_autopilot(budget, stop, cx))))
                        }),
                )
                .into_any_element(),
        )
    }

    fn milestone_card(&self, r: &Row, ctx: &Ctx, editor: Option<&Editor>, deps: &[(MilestoneId, String)], cx: &Context<Self>) -> AnyElement {
        self.milestone_card_at(r, ctx, editor, deps, (0, 1), cx)
    }

    /// Une étape : son titre, ce qui la rend atteinte, où elle en est, ses
    /// intentions, et ce que l'humain peut en faire. `place` : son rang dans
    /// son horizon et leur nombre (pour monter, descendre).
    fn milestone_card_at(&self, r: &Row, ctx: &Ctx, editor: Option<&Editor>, deps: &[(MilestoneId, String)], place: (usize, usize), cx: &Context<Self>) -> AnyElement {
        let m = &r.m;
        let id = m.id;
        if ctx.editing == Some(Some(id))
            && let Some(e) = editor
        {
            return editor_card(e, ctx.focused, deps, cx).into_any_element();
        }
        let dropping = ctx.dropping.as_ref().filter(|(d, _)| *d == id).map(|(_, input)| input.clone());
        let tone = phase_tone(r.phase);
        let (done, total) = r.tally;
        let open = m.is_open();

        let head = div()
            .flex()
            .items_center()
            .gap(u(sp::S4))
            .min_w_0()
            .child(ui::copy_id("rm-id", id.to_string()))
            .child(div().flex_1().min_w_0().truncate().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(m.title.clone()))
            .child(ui::state_pill(ui::capitalize(&r.phase.label()), tone, PillLead::Dot));

        let goal = (!m.goal.is_empty()).then(|| {
            div()
                .max_w(u(size::READING))
                .text_size(u(text::BASE))
                .line_height(relative(leading::RELAXED))
                .text_color(theme::text_secondary())
                .child(m.goal.clone())
        });
        let scope = (!m.scope.is_empty()).then(|| {
            div()
                .max_w(u(size::READING))
                .text_size(u(text::SM))
                .line_height(relative(leading::NORMAL))
                .text_color(theme::text_tertiary())
                .child(format!("Périmètre : {}", m.scope))
        });
        // Les critères de sortie : cochés quand le manager les a constatés au bilan.
        let criteria = (!m.criteria.is_empty()).then(|| {
            div().flex().flex_col().gap(u(sp::S2)).children(m.criteria.iter().map(|c| {
                let (mark, color) = if c.met { (IconName::Check, Tone::Success.text()) } else { (IconName::Minus, theme::text_disabled()) };
                div()
                    .flex()
                    .items_start()
                    .gap(u(sp::S4))
                    .text_size(u(text::SM))
                    .line_height(relative(leading::NORMAL))
                    .child(div().flex_none().pt(u(3.)).child(ui::icon(mark, 13., color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if c.met { theme::text_secondary() } else { theme::text_primary() })
                            .child(c.text.clone())
                            .when_some(c.evidence.clone(), |d, e| d.child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(e))),
                    )
            }))
        });
        let needs: Vec<String> = m
            .depends_on
            .iter()
            .map(|d| {
                let title = deps.iter().find(|(id, _)| id == d).map_or_else(String::new, |(_, t)| format!(" {t}"));
                format!("{d}{title}")
            })
            .collect();
        let needs = (!needs.is_empty()).then(|| ui::meta(format!("Dépend de {}", needs.join(" · "))));

        let progress = (total > 0).then(|| {
            let percent = u8::try_from(done * 100 / total).unwrap_or(100);
            div()
                .flex()
                .items_center()
                .gap(u(sp::S5))
                .child(ui::meter(percent, tone.or(Some(Tone::Neutral)), METER_W, 0.))
                .child(ui::meta(format!("{done} sur {} fusionnée{}", ui::plural(total, "tâche"), if done > 1 { "s" } else { "" })).font_features(theme::tabular()))
        });

        let intents = (!r.intents.is_empty()).then(|| {
            div().flex().flex_wrap().items_center().gap(u(sp::S3)).children(r.intents.iter().map(|(intent, title, status)| {
                let label = if title.is_empty() { intent.to_string() } else { format!("{intent} · {title}") };
                let intent = *intent;
                div()
                    .id(ElementId::Name(format!("rm-{id}-{intent}").into()))
                    .cursor_pointer()
                    .rounded_full()
                    .hover(|s| s.opacity(0.85))
                    .tooltip(ui::tooltip(format!("Ouvrir le fil de {intent}")))
                    .on_click(cx.listener(move |this, _, w, cx| this.select_intent(intent, w, cx)))
                    .child(ui::state_pill(label, intent_tone(*status), PillLead::Icon(IconName::Message)))
            }))
        });

        let closing = m.closed.as_ref().map(|c| {
            let why = if c.reason.is_empty() { String::new() } else { format!(" : {}", c.reason) };
            let verb = if m.status == MilestoneStatus::Reached { "Atteint" } else { "Écarté" };
            div().text_size(u(text::XS)).text_color(tone.map_or(theme::text_tertiary(), Tone::text)).child(format!("{verb} par {} {}{why}", c.by.label(), ui::ago(c.at, ctx.now)))
        });
        let origin = (m.by != zyvro_core::Actor::Human).then(|| ui::meta(format!("Proposé par {} {}", m.by.label(), ui::ago(m.at, ctx.now))));

        let actions = (dropping.is_none()).then(|| self.milestone_actions(r, place, cx));
        let drop_form = dropping.map(|input| {
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(u(sp::S4))
                .pt(u(sp::S2))
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::field("Pourquoi l’écarter", frame(ctx.focused == Some(Field::Reason)).child(Input::new(&input)), None, None)))
                .child(ui::actions([
                    ui::button(eid("rm-drop-no", id), "Annuler", ButtonKind::Ghost, Some("Échap"), false)
                        .on_click(cx.listener(|this, _, w, cx| this.close_roadmap_form(w, cx))),
                    ui::button(eid("rm-drop-ok", id), "Écarter", ButtonKind::Danger, Some("⏎"), false)
                        .on_click(cx.listener(|this, _, w, cx| this.confirm_drop_milestone(w, cx))),
                ]))
        });

        ui::card()
            .id(eid("rm-card", id))
            .flex()
            .flex_col()
            .gap(u(sp::S4))
            .px(u(sp::S8))
            .py(u(sp::S7))
            .when(!open, |c| c.opacity(0.7))
            .when(m.status == MilestoneStatus::Proposed, |c| c.border_1().border_dashed().border_color(Tone::Review.border()))
            .child(head)
            .children(goal)
            .children(scope)
            .children(criteria)
            .children(needs)
            .children(progress)
            .children(intents)
            .children(origin)
            .children(closing)
            .children(actions)
            .children(drop_form)
            .into_any_element()
    }

    /// Ce que l'humain peut faire d'une étape, selon où elle en est.
    fn milestone_actions(&self, r: &Row, (at, count): (usize, usize), cx: &Context<Self>) -> Div {
        let id = r.m.id;
        let mut buttons: Vec<AnyElement> = Vec::new();
        let edit = ui::button(eid("rm-edit", id), "Modifier", ButtonKind::Ghost, None, true)
            .on_click(cx.listener(move |this, _, w, cx| this.edit_milestone(Some(id), Horizon::Now, w, cx)))
            .into_any_element();
        let drop = ui::button(eid("rm-drop", id), "Écarter", ButtonKind::Ghost, None, true)
            .on_click(cx.listener(move |this, _, w, cx| this.start_dropping_milestone(id, w, cx)))
            .into_any_element();
        match r.m.status {
            MilestoneStatus::Proposed => {
                buttons.push(
                    ui::button(eid("rm-keep", id), "Garder", ButtonKind::Primary, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_milestone_status(id, MilestoneStatus::Active, cx)))
                        .into_any_element(),
                );
                buttons.push(edit);
                buttons.push(drop);
            }
            MilestoneStatus::Active => {
                if let Phase::Blocked(first) = r.phase {
                    // Un jalon ne se lance qu'une fois atteints ceux dont il dépend.
                    buttons.push(
                        ui::button_disabled(eid("rm-launch", id), format!("Après {first}"), ButtonKind::Secondary, true)
                            .tooltip(ui::tooltip(format!("Se lance quand {first} est atteint")))
                            .into_any_element(),
                    );
                } else if !r.phase.live() {
                    let label = if r.phase == Phase::Resume { "Reprendre" } else { "Lancer" };
                    buttons.push(
                        ui::button_icon(eid("rm-launch", id), IconName::Play, label, ButtonKind::Secondary, true)
                            .tooltip(ui::tooltip("Ouvre l’intention du jalon : le manager la mène jusqu’à ses critères de sortie ; tu lances son premier plan"))
                            .on_click(cx.listener(move |this, _, w, cx| this.launch_milestone(id, w, cx)))
                            .into_any_element(),
                    );
                }
                buttons.push(edit);
                if at > 0 {
                    buttons.push(
                        ui::icon_button(eid("rm-up", id), IconName::ChevronUp, "Monter")
                            .on_click(cx.listener(move |this, _, _, cx| this.shift_milestone(id, true, cx)))
                            .into_any_element(),
                    );
                }
                if at + 1 < count {
                    buttons.push(
                        ui::icon_button(eid("rm-down", id), IconName::ChevronDown, "Descendre")
                            .on_click(cx.listener(move |this, _, _, cx| this.shift_milestone(id, false, cx)))
                            .into_any_element(),
                    );
                }
                for horizon in Horizon::ALL.into_iter().filter(|h| *h != r.m.horizon) {
                    buttons.push(
                        ui::button(ElementId::Name(format!("rm-to-{horizon:?}-{id}").into()), format!("→ {}", horizon.label()), ButtonKind::Ghost, None, true)
                            .tooltip(ui::tooltip(format!("Ranger en « {} »", horizon.label())))
                            .on_click(cx.listener(move |this, _, _, cx| this.move_milestone(id, horizon, cx)))
                            .into_any_element(),
                    );
                }
                buttons.push(
                    ui::button_icon(eid("rm-reached", id), IconName::Check, "Atteint", ButtonKind::Ghost, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_milestone_status(id, MilestoneStatus::Reached, cx)))
                        .into_any_element(),
                );
                buttons.push(drop);
            }
            MilestoneStatus::Reached | MilestoneStatus::Dropped => {
                buttons.push(
                    ui::button(eid("rm-reopen", id), "Rouvrir", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_milestone_status(id, MilestoneStatus::Active, cx)))
                        .into_any_element(),
                );
            }
        }
        ui::actions(buttons).flex_wrap().ml(u(-sp::S5))
    }
}

/// L'éditeur : nouveau jalon (et son horizon) ou réécriture d'un jalon, avec
/// tout son contrat : objectif, périmètre, critères de sortie, dépendances.
fn editor_card(editor: &Editor, focused: Option<Field>, deps: &[(MilestoneId, String)], cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let heading = match editor.id {
        Some(id) => format!("Réécrire {id}"),
        None => "Nouveau jalon".to_owned(),
    };
    let choices: Vec<(MilestoneId, String)> = deps.iter().filter(|(id, _)| Some(*id) != editor.id).cloned().collect();
    let picked = editor.depends_on.clone();
    ui::card()
        .flex()
        .flex_col()
        .gap(u(sp::S7))
        .px(u(sp::S8))
        .py(u(sp::S8))
        .shadow(theme::shadow(2))
        .child(ui::display(heading, text::LG))
        .child(ui::field(
            "Horizon",
            div().flex().child(ui::segmented(Horizon::ALL.map(|h| {
                ui::segment(ElementId::Name(format!("rm-horizon-{h:?}").into()), h.label(), editor.horizon == h)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_milestone_horizon(h, cx)))
            }))),
            None,
            None,
        ))
        .child(ui::field("Jalon", frame(focused == Some(Field::Title)).font_weight(FontWeight::MEDIUM).child(Input::new(&editor.title)), None, None))
        .child(ui::field("Objectif", frame(focused == Some(Field::Goal)).child(Textarea::new(&editor.goal)), None, None))
        .child(ui::field("Périmètre", frame(focused == Some(Field::Scope)).child(Textarea::new(&editor.scope)), None, None))
        .child(ui::field(
            "Critères de sortie",
            frame(focused == Some(Field::Criteria)).child(Textarea::new(&editor.criteria)),
            Some("Un par ligne, vérifiables : le manager les constate à chaque bilan et ne livre pas le jalon tant qu’il en manque.".into()),
            None,
        ))
        .when(!choices.is_empty(), |c| {
            c.child(ui::field(
                "Dépend de",
                div().flex().flex_wrap().gap(u(sp::S3)).children(choices.into_iter().map(|(id, title)| {
                    let on = picked.contains(&id);
                    ui::segment(ElementId::Name(format!("rm-dep-{id}").into()), format!("{id} · {title}"), on)
                        .border_1()
                        .border_color(if on { Tone::Accent.border() } else { theme::border_subtle() })
                        .rounded(u(radius::MD))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_milestone_dep(id, cx)))
                })),
                Some("Il ne se lance qu’une fois ceux-ci atteints.".into()),
                None,
            ))
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::meta(crate::platform::keys_in_text("Entrée enregistre (Ctrl Entrée dans un texte) ; Échap annule."))))
                .child(ui::button("rm-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false).on_click(cx.listener(|this, _, w, cx| this.close_roadmap_form(w, cx))))
                .child(ui::button("rm-save", "Enregistrer", ButtonKind::Primary, None, false).on_click(cx.listener(|this, _, w, cx| this.save_milestone(w, cx)))),
        )
}
