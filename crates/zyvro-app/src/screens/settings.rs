//! Réglages : où vit le projet, comment les agents sont lancés et comment un
//! agent extérieur s'y branche.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, SharedString, div};
use serde_json::{Value, json};
use zyvro_core::policy::Policy;
use zyvro_core::{Actor, tools};

use super::section_title;
use crate::theme::{self, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Les seuils de pause proposés.
const PAUSES: [u8; 4] = [80, 90, 95, 100];

impl Workspace {
    pub(crate) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let root = self.engine.root().display().to_string();
        let replay = self.engine.replay();
        let config = self.agents.config();
        let project = [
            ("Projet", root.clone()),
            ("Journal", format!("{root}\\.zyvro\\events.jsonl · {} événements rejoués", replay.events)),
            ("Archivé", {
                let a = self.engine.read(|s| s.archived);
                if a.tasks + a.decisions == 0 {
                    "rien encore : le travail terminé quitte la mémoire au bout d’une semaine, et reste dans le journal".to_owned()
                } else {
                    format!("{} tâches, {} décisions, {} intentions terminées : hors mémoire, toujours dans le journal", a.tasks, a.decisions, a.intents)
                }
            }),
            ("Serveur MCP", self.mcp.url()),
        ];
        let sessions = if self.agents.sessions_possible() {
            let imposed = if config.max_sessions.is_some() { " (ZYVRO_MAX_SESSIONS)" } else { "" };
            let free = zyvro_engine::memory::available_mb().map_or_else(String::new, |mb| format!(" · {} de mémoire libre", zyvro_engine::memory::format_mb(mb)));
            format!("{} au plus en même temps{imposed}{free} · modèle {}", self.agents.max_sessions(), config.session_model)
        } else {
            "désactivées : ce dossier n’est pas un dépôt Git (chaque session travaille dans son worktree)".to_owned()
        };
        let agents = [
            ("Lancements", if self.agents.paused() { "suspendus".to_owned() } else { "actifs".to_owned() }),
            ("Manager", format!("{} exec · lecture seule · outils Zyvro approuvés d’avance", config.codex)),
            ("Sessions", sessions),
            (
                "Emplacements",
                format!(
                    "{} worktrees gardés d’une tâche à l’autre avec leurs builds (.zyvro\\worktrees\\slot-1…) : seul ce qui change est recompilé · ZYVRO_SLOTS",
                    self.agents.slots()
                ),
            ),
            (
                "Relecture croisée",
                if config.cross_review {
                    "Codex relit chaque tâche avant sa fusion, en lecture seule ; ses remarques repartent à la session (2 tours au plus), puis tu tranches".to_owned()
                } else {
                    "désactivée (ZYVRO_REVIEW=off) : tu relis seul".to_owned()
                },
            ),
            ("Permissions", if self.engine.read(|s| s.policy.autonomous) {
                "sessions autonomes : seules les actions à risque te reviennent, dans le fil de l’intention".to_owned()
            } else {
                "modifications de fichiers et commits acceptés dans le worktree, plus les commandes autorisées ci-dessus ; le reste te revient dans le fil de l’intention".to_owned()
            }),
            ("Vérifications", format!("{} min au plus par commande, une tâche à la fois", config.check_timeout.as_secs() / 60)),
            ("Après fusion", self.engine.read(|s| match &s.main_check {
                None => "pas encore lancée".to_owned(),
                Some(m) => {
                    let r = &m.run.results[0];
                    let verdict = if m.reverted_by.is_some() { format!("{}, fusion annulée", r.status.label()) } else { r.status.label().to_owned() };
                    format!("{} après la fusion de {} · {} · {} · {}", m.into, m.task, r.command, verdict, zyvro_core::text::format_duration(r.duration_ms))
                }
            })),
        ];
        div()
            .flex()
            .flex_col()
            .gap(u(24.))
            .child(self.render_policy(cx))
            .child(block("Projet", &project))
            .child(block("Agents", &agents))
            .child(self.render_checks_form(cx))
            .child(
                div()
                    .text_size(u(12.))
                    .text_color(theme::text_tertiary())
                    .child("Variables d’environnement : ZYVRO_MAX_SESSIONS, ZYVRO_SLOTS, ZYVRO_SESSION_MODEL, ZYVRO_AGENTS=off, ZYVRO_REVIEW=off, ZYVRO_CHECK_TIMEOUT (minutes), ZYVRO_CODEX, ZYVRO_CLAUDE."),
            )
            .into_any_element()
    }
}

impl Workspace {
    fn set_policy(&mut self, input: Value, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::POLICY_SET, input) {
            Ok(_) => self.notify("Réglages enregistrés", "Zyvro les applique dès maintenant.", cx),
            Err(e) => self.notify("Réglages refusés", &e.to_string(), cx),
        }
    }

    /// Ce que Zyvro fait seul, et jusqu'où : à la place des questions de routine.
    fn render_policy(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let policy: Policy = self.engine.read(|s| s.policy.clone());
        let choice = |id: String, label: String, on: bool| {
            ui::button(SharedString::from(id), label, if on { ButtonKind::Primary } else { ButtonKind::Ghost }, None, true)
        };
        let merge = div()
            .flex()
            .gap(u(6.))
            .child(
                choice("policy-merge-on".into(), "Oui".into(), policy.auto_merge)
                    .on_click(cx.listener(|this, _, _, cx| this.set_policy(json!({ "auto_merge": true }), cx))),
            )
            .child(
                choice("policy-merge-off".into(), "Non, je relis chaque tâche".into(), !policy.auto_merge)
                    .on_click(cx.listener(|this, _, _, cx| this.set_policy(json!({ "auto_merge": false }), cx))),
            );
        let free = div()
            .flex()
            .gap(u(6.))
            .child(
                choice("policy-free-on".into(), "Oui, sauf les actions à risque".into(), policy.autonomous)
                    .on_click(cx.listener(|this, _, _, cx| this.set_policy(json!({ "autonomous": true }), cx))),
            )
            .child(
                choice("policy-free-off".into(), "Non, je réponds à chaque demande".into(), !policy.autonomous)
                    .on_click(cx.listener(|this, _, _, cx| this.set_policy(json!({ "autonomous": false }), cx))),
            );
        let pause = div().flex().gap(u(6.)).children(PAUSES.into_iter().map(|p| {
            choice(format!("policy-pause-{p}"), if p == 100 { "à la limite".to_owned() } else { format!("{p} %") }, policy.pause_at == p)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "pause_at": p }), cx)))
        }));
        let imposed = self.agents.config().max_sessions;
        let sessions = div().flex().gap(u(6.)).children((1..=zyvro_core::policy::MAX_SESSIONS).map(|n| {
            choice(format!("policy-sessions-{n}"), n.to_string(), imposed.is_none() && policy.max_sessions == n)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "max_sessions": n }), cx)))
        }));
        let commands = policy.allowed_commands.clone();
        let allowed = if commands.is_empty() {
            div()
                .text_size(u(12.))
                .text_color(theme::text_tertiary())
                .child("aucune : « Toujours dans ce projet », sur une demande de session, en ajoute une")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(u(6.))
                .children(commands.iter().enumerate().map(|(i, c)| {
                    let rest: Vec<String> = commands.iter().filter(|x| *x != c).cloned().collect();
                    div()
                        .id(SharedString::from(format!("policy-cmd-{i}")))
                        .flex()
                        .items_center()
                        .gap(u(6.))
                        .px(u(8.))
                        .py(u(3.))
                        .rounded(u(5.))
                        .border_1()
                        .border_color(theme::border_default())
                        .font_family(theme::font_mono())
                        .text_size(u(12.))
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme::focus_ring()))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "allowed_commands": rest }), cx)))
                        .child(c.clone())
                        .child(ui::icon(zyvro_core::IconName::Close, 11., theme::text_tertiary()))
                }))
                .into_any_element()
        };
        let row = |label: &str, hint: &str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(u(16.))
                .px(u(16.))
                .py(u(10.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .w(u(260.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(u(2.))
                        .child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(label.to_owned()))
                        .child(div().text_size(u(11.)).text_color(theme::text_tertiary()).child(hint.to_owned())),
                )
                .child(div().flex_1().min_w_0().child(control))
        };
        div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(section_title("Ce que Zyvro fait seul", None))
            .child(
                ui::card()
                    .overflow_hidden()
                    .child(row(
                        "Sessions autonomes",
                        "tout ce qui reste dans leur emplacement de travail ; te sont posés : publier, installer, arrêter un programme, toucher hors de leur dossier",
                        free.into_any_element(),
                    ))
                    .child(row(
                        "Fusionner les tâches vertes",
                        "vérifications passées et relecture de Codex approuvée",
                        merge.into_any_element(),
                    ))
                    .child(row(
                        "Sessions en même temps",
                        &match imposed {
                            Some(n) => format!("imposé à {n} par ZYVRO_MAX_SESSIONS"),
                            None => format!(
                                "au plus ; moins si la mémoire libre manque (environ {} par session et ses compilations)",
                                zyvro_engine::memory::format_mb(zyvro_engine::memory::SESSION_NEEDS_MB)
                            ),
                        },
                        sessions.into_any_element(),
                    ))
                    .child(row(
                        "Mettre les agents en pause",
                        "quand un abonnement atteint ce seuil, jusqu’à sa réinitialisation",
                        pause.into_any_element(),
                    ))
                    .child(row("Commandes autorisées", "lancées par les sessions sans demander ; un clic en retire une", allowed)),
            )
    }
}

fn block(title: &str, rows: &[(&str, String)]) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .child(section_title(title, None))
        .child(ui::card().overflow_hidden().children(rows.iter().map(|(label, value)| {
            div()
                .flex()
                .items_center()
                .gap(u(16.))
                .px(u(16.))
                .min_h(u(40.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(div().w(u(120.)).flex_none().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::text_secondary()).child(label.to_string()))
                .child(div().flex_1().min_w_0().truncate().font_family(theme::font_mono()).text_size(u(12.)).child(value.clone()))
        })))
}
