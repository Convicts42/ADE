//! La revue d'une tâche : ce que la session a fait, le diff de sa branche, et
//! la décision — approuver (Zyvro fusionne) ou demander des changements (la
//! session reprend avec ton retour).

use std::sync::Arc;

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Focusable, FontWeight, Subscription, Window, div, relative};
use serde_json::json;
use zyvro_core::IconName;
use zyvro_core::checks::{CheckRun, CheckStatus};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::diff::{DiffStats, FileDiff, LineKind};
use zyvro_core::ids::{DecisionId, TaskId};
use zyvro_core::review::{AgentReview, Severity, Verdict};
use zyvro_core::tools;
use zyvro_core::work::{GateKind, GateState, Stage, Task};
use zyvro_core::Actor;
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::actions as act;
use crate::screens::{empty_state, mono, section_title};
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Au-delà, le diff est tronqué à l'écran (il reste entier dans Git).
const MAX_LINES: usize = 1200;

pub(crate) enum ReviewDiff {
    Loading,
    /// Le diff, et le commit de fusion quand il vient de là (branche supprimée).
    Ready(Arc<Vec<FileDiff>>, Option<String>),
    Failed(String),
}

pub(crate) struct Review {
    pub(crate) task: TaskId,
    diff: ReviewDiff,
    note: Option<(Entity<TextareaState>, Subscription)>,
    /// Le compte rendu complet est déplié.
    full_report: bool,
}

impl Review {
    /// Un retour est en cours d'écriture.
    pub(crate) fn writing(&self) -> bool {
        self.note.is_some()
    }

    pub(crate) fn note_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.note.as_ref().is_some_and(|(input, _)| input.read(cx).focus_handle(cx).is_focused(window))
    }
}

/// La décision ouverte qui porte sur cette tâche (revue ou fusion).
fn open_decision(engine: &zyvro_engine::Engine, task: TaskId) -> Option<Decision> {
    engine.read(|s| {
        s.open_decisions()
            .find(|d| d.task == Some(task) && matches!(d.kind, DecisionKind::Review | DecisionKind::Merge))
            .cloned()
    })
}

impl Workspace {
    pub(crate) fn open_review(&mut self, task: TaskId, with_note: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.review = Some(Review { task, diff: ReviewDiff::Loading, note: None, full_report: false });
        self.load_diff(task, cx);
        if with_note {
            self.open_note(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Le diff se calcule hors du thread de l'interface.
    fn load_diff(&mut self, task: TaskId, cx: &mut Context<Self>) {
        let root = self.engine.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            // Sa branche, sinon (fusionnée, branche supprimée) ce que sa fusion a apporté.
            let diff = cx
                .background_executor()
                .spawn(async move {
                    git::task_diff(&root, task)
                        .map(|files| (files, None))
                        .or_else(|e| git::merged_task_diff(&root, task).map(|(sha, files)| (files, Some(sha))).map_err(|_| e))
                })
                .await;
            this.update(cx, |ws, cx| {
                if let Some(review) = ws.review.as_mut().filter(|r| r.task == task) {
                    review.diff = match diff {
                        Ok((files, merge)) => ReviewDiff::Ready(Arc::new(files), merge),
                        Err(e) => ReviewDiff::Failed(e),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_mut() else { return };
        if review.note.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .placeholder("Ce qu’il faut changer, et pourquoi. La session reprendra avec ce retour.")
            });
            let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary: true, .. } = event {
                    this.send_changes(window, cx);
                }
            });
            review.note = Some((input, subscription));
        }
        if let Some((input, _)) = &review.note {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn close_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut() {
            review.note = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn send_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else { return };
        let task = review.task;
        let note = review.note.as_ref().map(|(input, _)| input.read(cx).value().trim().to_owned()).unwrap_or_default();
        if note.is_empty() {
            self.notify("Un mot pour la session", "Dis ce qu’il faut changer : la session reprendra avec ce retour.", cx);
            return;
        }
        let Some(decision) = open_decision(&self.engine, task).filter(|d| d.kind == DecisionKind::Review) else {
            self.notify("Plus de revue ouverte", &format!("{task} n’attend plus de revue."), cx);
            return;
        };
        self.resolve_with_note(decision.id, &format!("changes/{task}"), Some(note), cx);
        if let Some(review) = self.review.as_mut() {
            review.note = None;
        }
        // Le champ disparaît : le clavier revient à la fenêtre.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Répond à une décision. « Demander des changements » ouvre la revue
    /// avec la note : un retour sans explication n'aide pas la session.
    pub(crate) fn answer(&mut self, decision: DecisionId, answer: &str, task: Option<TaskId>, window: &mut Window, cx: &mut Context<Self>) {
        match (answer.split_once('/'), task) {
            (Some(("changes", _)), Some(task)) => {
                if self.review.as_ref().is_some_and(|r| r.task == task) {
                    self.open_note(window, cx);
                } else {
                    self.open_review(task, true, window, cx);
                }
            }
            _ => self.resolve(decision, answer, cx),
        }
    }

    pub(crate) fn resolve_with_note(&mut self, decision: DecisionId, answer: &str, note: Option<String>, cx: &mut Context<Self>) {
        let result = self.engine.call(
            &Actor::Human,
            tools::DECISION_RESOLVE,
            json!({ "decision": decision, "answer": answer, "note": note }),
        );
        match result {
            Ok(out) => {
                let label = out["label"].as_str().unwrap_or(answer).to_owned();
                self.notify(&format!("Réponse enregistrée pour {decision}"), &format!("« {label} »."), cx);
            }
            Err(e) => self.notify("Réponse refusée", &e.to_string(), cx),
        }
    }

    /// Touches de l'écran de revue : les raccourcis de la décision ouverte,
    /// Échap pour revenir. Rien quand on tape dans la note.
    pub(crate) fn review_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(review) = self.review.as_ref() else { return false };
        if review.note_focused(window, cx) {
            return false;
        }
        let task = review.task;
        let Some(decision) = open_decision(&self.engine, task) else { return false };
        let hit = decision
            .actions
            .iter()
            .find(|a| a.key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(key)))
            .map(|a| a.id.clone());
        match hit {
            Some(answer) => {
                self.answer(decision.id, &answer, Some(task), window, cx);
                true
            }
            None => false,
        }
    }

    /// La revue ; `panel` : dans le panneau à droite du fil, plus serrée.
    pub(crate) fn render_review(&mut self, panel: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(review) = self.review.as_ref() else { return div().into_any_element() };
        let task_id = review.task;
        // `read` : l'état du moteur, ou celui d'une intention archivée relue du journal.
        let reviews: Vec<AgentReview> = self.read(|s| s.reviews.get(&task_id).cloned().unwrap_or_default());
        let check_run: Option<CheckRun> = self.read(|s| s.check_runs.get(&task_id).and_then(|v| v.last()).cloned());
        let Some((task, flag)) = self.read(|s| s.tasks.get(&task_id).map(|t| (t.clone(), s.effective_flag(t)))) else {
            return empty_state(IconName::Alert, None, "Tâche introuvable", "Elle n’existe pas dans ce projet.").into_any_element();
        };
        let decision = open_decision(&self.engine, task_id);
        let note = review.note.as_ref().map(|(input, _)| input.clone());
        let full_report = review.full_report;
        let live = self.agents.agents().into_iter().find(|a| a.kind != AgentKind::Manager && a.target == task_id.to_string());
        let now = zyvro_engine::engine::now_ms();
        let note_focused = review.note_focused(window, cx);
        let diff = match &review.diff {
            ReviewDiff::Loading => None,
            ReviewDiff::Ready(files, merge) => Some(Ok((files.clone(), merge.clone()))),
            ReviewDiff::Failed(e) => Some(Err(e.clone())),
        };

        let page = div().flex().flex_col().w_full().min_h_full();
        let page = if panel { page.gap(u(16.)).px(u(20.)).py(u(16.)) } else { page.gap(u(20.)).max_w(u(1180.)).mx_auto().px(u(40.)).py(u(28.)) };
        page.child(if panel {
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().flex_1().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("Revue de {task_id}, à côté du fil")))
                .child(
                    ui::button("review-back", "Fermer", ButtonKind::Ghost, Some("Échap"), true)
                        .on_click(cx.listener(|this, _, w, cx| this.close_review(w, cx))),
                )
        } else {
            div().flex().child(
                ui::button("review-back", "Retour", ButtonKind::Ghost, Some("Échap"), true)
                    .on_click(cx.listener(|this, _, w, cx| this.close_review(w, cx))),
            )
        })
            .child(header(&task, flag, panel))
            .child(summary(&task))
            .when_some(live, |page, agent| page.child(live_card(&agent, now)))
            .when_some(task.report.clone(), |page, report| page.child(report_card(&report, full_report, cx)))
            .when(check_run.is_some() || checks_running(&task), |page| page.child(checks_card(check_run.as_ref(), checks_running(&task))))
            .when(!reviews.is_empty() || task.gates.get(GateKind::Review) == GateState::Running, |page| {
                page.child(cross_review(&reviews, task.gates.get(GateKind::Review) == GateState::Running))
            })
            .when_some(decision, |page, d| page.child(self.decision_bar(&d, &task, cx)))
            .when_some(note, |page, input| page.child(note_box(input, note_focused, cx)))
            .child(match diff {
                _ if task.untouched() => {
                    let why = match self.agents.start_blocker() {
                        Some(b) if task.stage == Stage::Ready => format!("Elle est prête, mais {}", b.long),
                        _ if task.stage == Stage::Draft => "Elle est proposée : elle démarrera quand tu lanceras le plan.".to_owned(),
                        _ => "Elle démarrera dès qu’une session et un emplacement seront libres.".to_owned(),
                    };
                    empty_state(IconName::Clock, None, "Pas encore commencée", &format!("Aucune session ne l’a prise, donc pas encore de branche ni de diff. {why}"))
                        .into_any_element()
                }
                None => div().text_size(u(12.)).text_color(theme::text_tertiary()).child("Calcul du diff…").into_any_element(),
                Some(Err(_)) if task.stage == Stage::Merged => div()
                    .text_size(u(12.))
                    .text_color(theme::text_secondary())
                    .child("Fusionnée : sa branche a été supprimée, son travail est dans la branche de Zyvro.")
                    .into_any_element(),
                Some(Err(e)) => empty_state(IconName::Alert, Some(Tone::Drift), "Diff indisponible", &e).into_any_element(),
                Some(Ok((files, merge))) => diff_view(&files, merge.as_deref()).into_any_element(),
            })
            .into_any_element()
    }

    fn decision_bar(&self, d: &Decision, task: &Task, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, tone) = ui::decision_style(d.kind);
        let id = d.id;
        let task_id = task.id;
        ui::card()
            .border_color(theme::focus_ring())
            .flex()
            .flex_col()
            .gap(u(10.))
            .px(u(16.))
            .py(u(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(ui::tile(icon, 24., 14., Some(tone)))
                    .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(d.title.clone()))
                    .child(div().ml_auto().child(mono(id.to_string()))),
            )
            .when_some(d.body.clone().filter(|b| !b.is_empty() && d.kind == DecisionKind::Merge), |c, body| {
                c.child(div().text_size(u(12.)).text_color(theme::text_secondary()).child(body))
            })
            .child(div().flex().flex_wrap().gap(u(8.)).children(d.actions.iter().map(|a| {
                let answer = a.id.clone();
                ui::button(gpui_kit::SharedString::from(format!("review-{id}-{}", a.id)), a.label.clone(), ButtonKind::from(a.variant), a.key.as_deref(), false)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, Some(task_id), w, cx)))
            })))
    }
}

fn header(task: &Task, flag: Option<zyvro_core::work::Flag>, panel: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(10.))
                .child(mono(task.id.to_string()).text_size(u(13.)))
                .child(div().text_size(u(if panel { 16. } else { 20. })).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25)).child(task.title.clone()))
                .child(ui::pill(task.stage.label(), ui::stage_tone(task.stage), false))
                .when_some(flag, |d, f| d.child(ui::pill(f.label(), Some(ui::flag_tone(f)), false))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(8.))
                .child(ui::tag(task.role.label()))
                .child(ui::tag(task.lane.label()))
                .child(ui::tag(format!("Budget {}", task.budget_label())))
                .when_some(task.agent.clone(), |d, a| d.child(ui::tag(format!("Session {a}"))))
                .child(ui::tag(git::task_branch(task.id)).font_family(theme::font_mono()))
                .child(div().ml(u(8.)).child(ui::gates(&task.gates, false)))
                .when(!panel, |d| {
                    d.child(
                        div()
                            .text_size(u(11.))
                            .text_color(theme::text_tertiary())
                            .child(GateKind::ALL.map(|g| format!("{} {}", g.letter(), g.label())).join(" · ")),
                    )
                }),
        )
}

fn summary(task: &Task) -> impl IntoElement {
    // Le compte rendu de la session quand elle en a rendu un ; la dernière
    // activité (souvent celle de Zyvro : vérifiée, fusionnée…) dit où en est la tâche.
    let report = task.summary.clone().or_else(|| task.activity.clone());
    let status = task.activity.clone().filter(|a| task.summary.as_ref().is_some_and(|s| s != a));
    ui::card()
        .flex()
        .flex_col()
        .gap(u(10.))
        .px(u(16.))
        .py(u(14.))
        .when_some(report, |c, report| {
            c.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(ui::label("Ce que dit la session"))
                    .child(div().text_size(u(13.)).line_height(relative(1.5)).child(report)),
            )
        })
        .when_some(status, |c, status| {
            c.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(ui::label("Où elle en est"))
                    .child(div().text_size(u(12.)).line_height(relative(1.5)).text_color(theme::text_secondary()).child(status)),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(4.))
                .child(ui::label("Brief du manager"))
                .child(div().text_size(u(12.)).line_height(relative(1.55)).text_color(theme::text_secondary()).child(task.brief.clone())),
        )
}

/// Ce que fait l'agent sur cette tâche, en direct : ses dernières étapes.
fn live_card(agent: &AgentInfo, now: u64) -> impl IntoElement {
    let who = match agent.kind {
        AgentKind::Reviewer => "Le relecteur Codex",
        _ => "La session",
    };
    let header = format!(
        "{who} travaille · depuis {} · {} jetons",
        zyvro_core::text::format_duration(now.saturating_sub(agent.started_at)),
        zyvro_core::cost::format_tokens(agent.tokens)
    );
    let steps: Vec<_> = agent.steps.iter().rev().take(LIVE_STEPS).collect();
    let empty = steps.is_empty();
    ui::card()
        .flex()
        .flex_col()
        .gap(u(6.))
        .px(u(16.))
        .py(u(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::dot(Some(Tone::Running), true))
                .child(ui::label("En direct"))
                .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(header)),
        )
        .when(empty, |c| c.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child("Elle démarre…")))
        .children(steps.into_iter().enumerate().map(|(i, step)| {
            div()
                .flex()
                .items_start()
                .gap(u(10.))
                .child(
                    div()
                        .w(u(52.))
                        .flex_none()
                        .text_size(u(11.))
                        .text_color(theme::text_tertiary())
                        .child(zyvro_core::text::format_duration(now.saturating_sub(step.at))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(u(12.))
                        .line_height(relative(1.45))
                        .text_color(if i == 0 { theme::text_primary() } else { theme::text_secondary() })
                        .child(step.text.clone()),
                )
        }))
}

/// Étapes montrées en direct dans la revue.
const LIVE_STEPS: usize = 12;
/// Lignes du compte rendu montrées avant « Tout afficher ».
const REPORT_PREVIEW_LINES: usize = 18;

/// Le compte rendu complet de la session (un audit, une analyse…), mis en
/// forme simplement : titres, puces, tableaux en chasse fixe.
fn report_card(report: &str, open: bool, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let lines: Vec<&str> = report.lines().collect();
    let long = lines.len() > REPORT_PREVIEW_LINES;
    let shown = if open || !long { lines.len() } else { REPORT_PREVIEW_LINES };
    ui::card()
        .flex()
        .flex_col()
        .gap(u(3.))
        .px(u(16.))
        .py(u(14.))
        .child(div().pb(u(4.)).child(ui::label("Compte rendu complet de la session")))
        .children(lines[..shown].iter().map(|line| report_line(line)))
        .when(long, |c| {
            c.child(
                div().pt(u(6.)).child(
                    ui::button("report-toggle", if open { "Réduire" } else { "Tout afficher" }, ButtonKind::Ghost, None, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(r) = this.review.as_mut() {
                                r.full_report = !r.full_report;
                            }
                            cx.notify();
                        },
                    )),
                ),
            )
        })
}

fn report_line(line: &str) -> AnyElement {
    let trimmed = line.trim_end();
    if trimmed.trim().is_empty() {
        return div().h(u(6.)).into_any_element();
    }
    if let Some(title) = trimmed.strip_prefix('#') {
        return div()
            .pt(u(6.))
            .text_size(u(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.trim_start_matches('#').trim().to_owned())
            .into_any_element();
    }
    if trimmed.trim_start().starts_with('|') {
        // Une ligne de séparation de tableau n'apporte rien à l'écran.
        if trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            return div().into_any_element();
        }
        return div()
            .font_family(theme::font_mono())
            .text_size(u(11.))
            .text_color(theme::text_secondary())
            .child(trimmed.to_owned())
            .into_any_element();
    }
    div()
        .text_size(u(12.5))
        .line_height(relative(1.5))
        .text_color(theme::text_secondary())
        .child(trimmed.replace("**", ""))
        .into_any_element()
}

fn checks_running(task: &Task) -> bool {
    [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().any(|g| task.gates.get(g) == GateState::Running)
}

/// Lignes de sortie montrées pour un échec ; le reste est dans le journal.
const OUTPUT_LINES: usize = 24;

/// Les vérifications du projet lancées par Zyvro sur le dernier commit vérifié.
fn checks_card(run: Option<&CheckRun>, running: bool) -> impl IntoElement {
    ui::card()
        .flex()
        .flex_col()
        .gap(u(10.))
        .px(u(16.))
        .py(u(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::label("Vérifications du projet"))
                .when(running, |d| d.child(ui::pill("En cours", Some(Tone::Running), true)))
                .when_some(run.filter(|_| !running), |d, r| {
                    d.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("commit {}", &r.commit[..r.commit.len().min(7)])))
                }),
        )
        .when_some(run.filter(|r| r.dirty && !running), |c, _| {
            c.child(
                div()
                    .text_size(u(12.))
                    .text_color(Tone::Attention.text())
                    .child("Pas lancées : le worktree avait des modifications non commitées."),
            )
        })
        .when_some(run.filter(|_| !running), |c, r| {
            c.children(r.results.iter().map(|res| {
                let tone = match res.status {
                    CheckStatus::Passed => Some(Tone::Success),
                    CheckStatus::Failed | CheckStatus::TimedOut => Some(Tone::Danger),
                    CheckStatus::Skipped | CheckStatus::Unneeded => None,
                };
                let lines: Vec<&str> = res.output.trim().lines().collect();
                let shown = lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n");
                div()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(10.))
                            .child(div().w(u(56.)).flex_none().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(res.gate.label()))
                            .child(div().flex_1().min_w_0().child(mono(res.command.clone())))
                            .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(zyvro_core::text::format_duration(res.duration_ms)))
                            .child(ui::pill(res.status.label(), tone, true)),
                    )
                    .when(res.status != CheckStatus::Passed && !shown.is_empty(), |d| {
                        d.child(
                            div()
                                .px(u(10.))
                                .py(u(8.))
                                .rounded(u(6.))
                                .bg(gpui_kit::rgb(0x0A0B0F))
                                .font_family(theme::font_mono())
                                .text_size(u(11.))
                                .line_height(relative(1.45))
                                .text_color(theme::text_secondary())
                                .child(shown),
                        )
                    })
            }))
        })
}

/// La relecture croisée : chaque tour, le plus récent d'abord.
fn cross_review(reviews: &[AgentReview], running: bool) -> impl IntoElement {
    ui::card()
        .flex()
        .flex_col()
        .gap(u(12.))
        .px(u(16.))
        .py(u(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(ui::label("Relecture croisée"))
                .when(running, |d| d.child(ui::pill("En cours · Codex", Some(Tone::Running), true))),
        )
        .children(reviews.iter().enumerate().rev().map(|(i, r)| {
            let tone = match r.verdict {
                Verdict::Approve => Tone::Success,
                Verdict::Changes => Tone::Attention,
            };
            div()
                .flex()
                .flex_col()
                .gap(u(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .child(ui::pill(r.verdict.label(), Some(tone), true))
                        .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("Tour {} · {}", i + 1, r.by))),
                )
                .child(div().text_size(u(13.)).line_height(relative(1.5)).child(r.summary.clone()))
                .children(r.findings.iter().map(|f| {
                    let tone = match f.severity {
                        Severity::Blocking => Some(Tone::Danger),
                        Severity::Major => Some(Tone::Attention),
                        Severity::Minor => None,
                    };
                    let place = match (&f.file, f.line) {
                        (Some(file), Some(line)) => Some(format!("{file}:{line}")),
                        (Some(file), None) => Some(file.clone()),
                        _ => None,
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(u(8.))
                        .pl(u(4.))
                        .child(div().flex_none().child(ui::pill(f.severity.label(), tone, true)))
                        .when_some(place, |d, p| d.child(div().flex_none().child(mono(p))))
                        .child(div().flex_1().min_w_0().text_size(u(12.)).line_height(relative(1.5)).child(f.text.clone()))
                }))
        }))
}

fn note_box(input: Entity<TextareaState>, focused: bool, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .id("review-note")
        .key_context("ReviewNote")
        .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_note(w, cx)))
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(ui::label("Changements demandés"))
        .child(
            div()
                .px(u(12.))
                .py(u(10.))
                .rounded(u(6.))
                .bg(gpui_kit::rgb(0x0A0B0F))
                .border_1()
                .border_color(if focused { theme::focus_ring() } else { theme::border_default() })
                .text_size(u(13.))
                .line_height(relative(1.5))
                .child(Textarea::new(&input)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().flex_1().text_size(u(11.)).text_color(theme::text_tertiary()).child("La session reprend sa conversation avec ce retour, sur sa branche."))
                .child(ui::button("note-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false).on_click(cx.listener(|this, _, w, cx| this.close_note(w, cx))))
                .child(ui::button("note-send", "Renvoyer à la session", ButtonKind::Primary, Some("Ctrl ⏎"), false).on_click(cx.listener(|this, _, w, cx| this.send_changes(w, cx)))),
        )
}

fn diff_view(files: &[FileDiff], merge: Option<&str>) -> impl IntoElement {
    let stats = DiffStats::of(files);
    let mut budget = MAX_LINES;
    let total: usize = files.iter().flat_map(|f| f.hunks.iter()).map(|h| h.lines.len() + 1).sum();
    div()
        .flex()
        .flex_col()
        .gap(u(12.))
        .child(
            section_title(if merge.is_some() { "Ce que la fusion a apporté" } else { "Diff" }, None)
                .child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child(stats.label()))
                .when_some(merge, |d, sha| {
                    d.child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(format!("commit {} · sa branche a été supprimée", &sha[..sha.len().min(7)])))
                }),
        )
        .when(files.is_empty(), |d| {
            d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child("Aucun changement sur la branche."))
        })
        .children(files.iter().enumerate().map(|(i, file)| {
            let shown = budget;
            let used: usize = file.hunks.iter().map(|h| h.lines.len() + 1).sum();
            budget = budget.saturating_sub(used);
            file_card(i, file, shown)
        }))
        .when(total > MAX_LINES, |d| {
            d.child(div().text_size(u(12.)).text_color(theme::text_tertiary()).child(format!(
                "{} lignes de plus non affichées : le diff complet est sur la branche.",
                total - MAX_LINES
            )))
        })
}

fn file_card(index: usize, file: &FileDiff, mut budget: usize) -> impl IntoElement {
    let badge = if file.created {
        Some("nouveau".to_owned())
    } else if file.deleted {
        Some("supprimé".to_owned())
    } else {
        file.renamed_from.as_ref().map(|from| format!("renommé depuis {from}"))
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    for hunk in &file.hunks {
        if budget == 0 {
            break;
        }
        budget -= 1;
        rows.push(
            div()
                .px(u(12.))
                .h(u(20.))
                .bg(Tone::Accent.subtle())
                .text_color(theme::text_tertiary())
                .whitespace_nowrap()
                .child(hunk.header.clone())
                .into_any_element(),
        );
        for line in &hunk.lines {
            if budget == 0 {
                break;
            }
            budget -= 1;
            rows.push(diff_line(line.kind, line.old, line.new, &line.text).into_any_element());
        }
    }
    ui::card()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .px(u(12.))
                .h(u(36.))
                .bg(theme::bg_panel())
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(ui::icon(IconName::File, 14., theme::text_secondary()))
                .child(div().font_family(theme::font_mono()).text_size(u(12.)).child(file.path.clone()))
                .when_some(badge, |d, b| d.child(ui::tag(b)))
                .when(file.binary, |d| d.child(ui::tag("binaire")))
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .gap(u(8.))
                        .font_family(theme::font_mono())
                        .text_size(u(12.))
                        .child(div().text_color(Tone::Success.text()).child(format!("+{}", file.added)))
                        .child(div().text_color(Tone::Danger.text()).child(format!("−{}", file.removed))),
                ),
        )
        .child(
            div()
                .id(("diff-file", index))
                .overflow_x_scroll()
                .flex()
                .flex_col()
                .font_family(theme::font_mono())
                .text_size(u(12.))
                .line_height(u(20.))
                .text_color(gpui_kit::rgb(0xD5DAE3))
                .children(rows),
        )
}

fn diff_line(kind: LineKind, old: Option<u32>, new: Option<u32>, text: &str) -> impl IntoElement {
    let (bg, sign, sign_color) = match kind {
        LineKind::Added => (Some(gpui_kit::rgba(0x3DBE7E1C)), "+", Tone::Success.text()),
        LineKind::Removed => (Some(gpui_kit::rgba(0xF0565E1C)), "-", Tone::Danger.text()),
        LineKind::Context => (None, " ", theme::text_tertiary()),
    };
    let number = |n: Option<u32>| {
        div()
            .w(u(44.))
            .flex_none()
            .pr(u(8.))
            .text_right()
            .text_color(theme::text_tertiary())
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    div()
        .flex()
        .h(u(20.))
        .whitespace_nowrap()
        .when_some(bg, |d, bg| d.bg(bg))
        .child(number(old))
        .child(number(new))
        .child(div().w(u(18.)).flex_none().text_color(sign_color).child(sign))
        .child(div().flex_1().pr(u(12.)).child(text.replace('\t', "    ")))
}

impl Workspace {
    /// Ouvre la revue d'une tâche à côté du fil ; un second clic sur la même
    /// tâche (ou Échap) la referme.
    pub(crate) fn go_review(&mut self, task: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.as_ref().is_some_and(|r| r.task == task && !r.writing()) {
            self.close_review(window, cx);
        } else {
            self.open_review(task, false, window, cx);
        }
    }
}
