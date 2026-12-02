//! La feuille de route : ce que le projet veut atteindre au-delà d'une
//! intention, en Maintenant, Ensuite et Plus tard. Chaque étape dit ce qui la
//! rendra atteinte, quelles intentions la servent et ce qu'elles ont fait
//! avancer ; le manager y propose des étapes, que tu gardes ou écartes.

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
use crate::theme::{self, Tone, leading, size, sp, text, u};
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
        Phase::NotStarted | Phase::Dropped => None,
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
        let new_horizon = view.and_then(|v| v.editor.as_ref()).filter(|e| e.id.is_none()).map(|e| e.opened_in);

        let active = rows.iter().filter(|r| r.m.status == MilestoneStatus::Active).count();
        let reached = rows.iter().filter(|r| r.m.status == MilestoneStatus::Reached).count();
        let summary = if rows.is_empty() {
            "Ce que le projet veut atteindre au-delà d’une intention : chaque intention fait avancer une étape.".to_owned()
        } else {
            format!(
                "{} devant toi, {} atteinte{} : chaque intention fait avancer une étape, le manager dit quand elle est atteinte.",
                ui::plural(active, "étape"),
                reached,
                if reached > 1 { "s" } else { "" }
            )
        };
        let add = ui::button_icon("rm-add", IconName::Plus, "Ajouter une étape", ButtonKind::Primary, false)
            .on_click(cx.listener(|this, _, w, cx| this.edit_milestone(None, Horizon::Now, w, cx)));

        if rows.is_empty() && self.roadmap_view.as_ref().is_none_or(|v| v.editor.is_none()) {
            let body = div()
                .flex()
                .flex_col()
                .gap(u(sp::S7))
                .child(empty_page(
                    IconName::Flag,
                    "Pas encore de feuille de route",
                    "Écris ce que le projet doit atteindre, étape par étape : le manager y rattache chaque intention, note ce qu’elle a fait avancer et te dit quand une étape est atteinte. Il peut aussi t’en proposer une d’après le dépôt.",
                ))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .gap(u(sp::S4))
                        .child(
                            ui::button_icon("rm-empty-add", IconName::Plus, "Ajouter une étape", ButtonKind::Primary, false)
                                .on_click(cx.listener(|this, _, w, cx| this.edit_milestone(None, Horizon::Now, w, cx))),
                        )
                        .child(
                            ui::button_icon("rm-ask", IconName::Sparkle, "Demander au manager", ButtonKind::Secondary, false)
                                .on_click(cx.listener(|this, _, w, cx| this.ask_manager_for_roadmap(w, cx))),
                        ),
                );
            return Page::new(body).summary(summary).action(add);
        }

        let editor = self.roadmap_view.as_ref().and_then(|v| v.editor.as_ref());
        let proposed: Vec<&Row> = rows.iter().filter(|r| r.m.status == MilestoneStatus::Proposed).collect();
        let closed: Vec<&Row> = rows.iter().filter(|r| !r.m.is_open()).collect();

        let mut body = div()
            .id("roadmap")
            .key_context("RoadmapView")
            .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_roadmap_form(w, cx)))
            .flex()
            .flex_col()
            .gap(u(sp::S11));

        if !proposed.is_empty() {
            let cards: Vec<AnyElement> = proposed.iter().map(|r| self.milestone_card(r, &ctx, editor, cx)).collect();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S5))
                    .child(eyebrow("Proposées par le manager", Some(Tone::Review), Some("garde-les ou écarte-les".into())))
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
                format!("{} · {hint}", ui::plural(items.len(), "étape")).into()
            })));
            if new_horizon == Some(horizon)
                && let Some(e) = editor
            {
                list = list.child(editor_card(e, ctx.focused, cx));
            }
            if items.is_empty() && new_horizon != Some(horizon) {
                list = list.child(quiet(IconName::Flag, match horizon {
                    Horizon::Now => "Rien en « Maintenant » : monte une étape d’Ensuite, ou ajoute celle sur laquelle travailler.",
                    Horizon::Next => "Rien pour la suite pour l’instant.",
                    Horizon::Later => "Rien de plus lointain pour l’instant.",
                }));
            }
            let count = items.len();
            for (n, r) in items.into_iter().enumerate() {
                list = list.child(self.milestone_card_at(r, &ctx, editor, (n, count), cx));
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
            let title = format!("Atteintes et écartées ({})", closed.len());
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
                    section = section.child(self.milestone_card(r, &ctx, editor, cx));
                }
            }
            body = body.child(section);
        }

        Page::new(body).summary(summary).action(add)
    }

    fn milestone_card(&self, r: &Row, ctx: &Ctx, editor: Option<&Editor>, cx: &Context<Self>) -> AnyElement {
        self.milestone_card_at(r, ctx, editor, (0, 1), cx)
    }

    /// Une étape : son titre, ce qui la rend atteinte, où elle en est, ses
    /// intentions, et ce que l'humain peut en faire. `place` : son rang dans
    /// son horizon et leur nombre (pour monter, descendre).
    fn milestone_card_at(&self, r: &Row, ctx: &Ctx, editor: Option<&Editor>, place: (usize, usize), cx: &Context<Self>) -> AnyElement {
        let m = &r.m;
        let id = m.id;
        if ctx.editing == Some(Some(id))
            && let Some(e) = editor
        {
            return editor_card(e, ctx.focused, cx).into_any_element();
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
                .child(format!("Atteinte quand : {}", m.goal))
        });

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

        let last = m.last_progress().map(|p| {
            let from = p.intent.map_or_else(String::new, |i| format!(" ({i})"));
            ui::meta(format!("Dernier avancement{from}, {} : {}", ui::ago(p.at, ctx.now), p.text))
        });
        let closing = m.closed.as_ref().map(|c| {
            let why = if c.reason.is_empty() { String::new() } else { format!(" : {}", c.reason) };
            let verb = if m.status == MilestoneStatus::Reached { "Atteinte" } else { "Écartée" };
            div().text_size(u(text::XS)).text_color(tone.map_or(theme::text_tertiary(), Tone::text)).child(format!("{verb} par {} {}{why}", c.by.label(), ui::ago(c.at, ctx.now)))
        });
        let origin = (m.by != zyvro_core::Actor::Human).then(|| ui::meta(format!("Proposée par {} {}", m.by.label(), ui::ago(m.at, ctx.now))));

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
            .children(progress)
            .children(intents)
            .children(last)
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
                if !r.phase.live() {
                    let label = if r.phase == Phase::Resume { "Reprendre" } else { "Lancer" };
                    buttons.push(
                        ui::button_icon(eid("rm-launch", id), IconName::Play, label, ButtonKind::Secondary, true)
                            .tooltip(ui::tooltip("Ouvre une intention pour cette étape : le manager propose le plan, tu le lances"))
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
                    ui::button_icon(eid("rm-reached", id), IconName::Check, "Atteinte", ButtonKind::Ghost, true)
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

/// L'éditeur : nouvelle étape (et son horizon) ou réécriture d'une étape.
fn editor_card(editor: &Editor, focused: Option<Field>, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let heading = match editor.id {
        Some(id) => format!("Réécrire {id}"),
        None => "Nouvelle étape".to_owned(),
    };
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
        .child(ui::field("Étape", frame(focused == Some(Field::Title)).font_weight(FontWeight::MEDIUM).child(Input::new(&editor.title)), None, None))
        .child(ui::field(
            "Atteinte quand",
            frame(focused == Some(Field::Goal)).child(Textarea::new(&editor.goal)),
            Some("Vérifiable : le manager s’en sert pour dire si l’étape est atteinte.".into()),
            None,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::meta("Entrée enregistre (Ctrl Entrée dans le texte) ; Échap annule.")))
                .child(ui::button("rm-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false).on_click(cx.listener(|this, _, w, cx| this.close_roadmap_form(w, cx))))
                .child(ui::button("rm-save", "Enregistrer", ButtonKind::Primary, None, false).on_click(cx.listener(|this, _, w, cx| this.save_milestone(w, cx)))),
        )
}
