//! Réglages : ce que Zyvro fait seul, les vérifications du projet,
//! l'apparence, où vit le projet et comment les agents sont lancés.

use std::path::MAIN_SEPARATOR as SEP;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, SharedString, div};
use serde_json::{Value, json};
use zyvro_core::policy::Policy;
use zyvro_core::{Action, Actor, IconName, tools};

use super::section_title;
use crate::theme::{self, Tone, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Les seuils de pause proposés.
const PAUSES: [u8; 4] = [80, 90, 95, 100];
/// La valeur du zoom (« 125 % ») ne fait pas bouger les boutons voisins.
const ZOOM_VALUE_W: f32 = 48.;

/// Une section de réglages : son titre, puis ses lignes dans une carte.
fn block(title: &str, rows: impl IntoIterator<Item = Div>) -> Div {
    let mut rows: Vec<Div> = rows.into_iter().collect();
    // La carte porte déjà une bordure : la dernière ligne n'en ajoute pas.
    if let Some(last) = rows.pop() {
        rows.push(last.border_color(theme::transparent()));
    }
    div().flex().flex_col().gap(u(sp::S5)).child(section_title(title, None)).child(ui::card().overflow_hidden().children(rows))
}

/// Une valeur d'information : texte courant, qui passe à la ligne.
fn info(t: impl Into<SharedString>) -> Div {
    div().child(t.into())
}

impl Workspace {
    pub(crate) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S10))
            .child(self.render_policy(cx))
            .child(self.render_checks_form(cx))
            .child(self.render_appearance(cx))
            .child(self.render_project_info())
            .child(self.render_agents_info(cx))
            .into_any_element()
    }

    fn set_policy(&mut self, input: Value, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::POLICY_SET, input) {
            Ok(_) => self.notify("Réglages enregistrés", "Zyvro les applique dès maintenant.", cx),
            Err(e) => self.notify("Réglages refusés", &e.to_string(), cx),
        }
    }

    /// Ce que Zyvro fait seul, et jusqu'où : à la place des questions de routine.
    fn render_policy(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let policy: Policy = self.engine.read(|s| s.policy.clone());
        let removing = self.checks_form.as_ref().and_then(|f| f.removing.clone());
        let (autonomous, auto_merge) = (policy.autonomous, policy.auto_merge);
        let free = ui::switch("policy-free", autonomous)
            .tooltip(ui::tooltip(if autonomous { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "autonomous": !autonomous }), cx)));
        let merge = ui::switch("policy-merge", auto_merge)
            .tooltip(ui::tooltip(if auto_merge { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "auto_merge": !auto_merge }), cx)));
        let pause = ui::segmented(PAUSES.map(|p| {
            ui::segment(SharedString::from(format!("policy-pause-{p}")), if p == 100 { "À la limite".to_owned() } else { format!("{p} %") }, policy.pause_at == p)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "pause_at": p }), cx)))
        }));
        let imposed = self.agents.config().max_sessions;
        let sessions = ui::segmented((1..=zyvro_core::policy::MAX_SESSIONS).map(|n| {
            ui::segment(SharedString::from(format!("policy-sessions-{n}")), n.to_string(), imposed.is_none() && policy.max_sessions == n)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "max_sessions": n }), cx)))
        }));
        let sessions_hint = match imposed {
            Some(n) => format!("Imposé à {n} par la variable ZYVRO_MAX_SESSIONS."),
            None => format!(
                "Au plus ; moins si la mémoire libre manque (environ {} par session).",
                zyvro_engine::memory::format_mb(zyvro_engine::memory::SESSION_NEEDS_MB)
            ),
        };

        let commands = policy.allowed_commands.clone();
        let allowed = if commands.is_empty() {
            ui::meta("Aucune pour l’instant.").into_any_element()
        } else {
            let chips = div().flex().flex_wrap().justify_end().gap(u(sp::S3)).children(commands.iter().enumerate().map(|(i, c)| {
                let armed = removing.as_deref() == Some(c.as_str());
                let command = c.clone();
                ui::chip(armed).child(c.clone()).child(
                    ui::chip_remove(SharedString::from(format!("policy-cmd-{i}")), "Retirer cette commande")
                        .on_click(cx.listener(move |this, _, _, cx| this.arm_command_removal(Some(command.clone()), cx))),
                )
            }));
            let confirm = removing.filter(|r| commands.contains(r)).map(|r| {
                let rest: Vec<String> = commands.iter().filter(|x| **x != r).cloned().collect();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(u(sp::S4))
                    .px(u(sp::S5))
                    .py(u(sp::S3))
                    .rounded(u(theme::radius::MD))
                    .border_1()
                    .border_color(Tone::Danger.border())
                    .bg(Tone::Danger.subtle())
                    .child(div().text_size(u(text::SM)).child(format!("Les sessions devront demander avant « {r} ».")))
                    .child(
                        ui::button("policy-cmd-cancel", "Garder", ButtonKind::Ghost, None, true)
                            .on_click(cx.listener(|this, _, _, cx| this.arm_command_removal(None, cx))),
                    )
                    .child(ui::button("policy-cmd-remove", "Retirer", ButtonKind::Danger, None, true).on_click(cx.listener(move |this, _, _, cx| {
                        this.arm_command_removal(None, cx);
                        this.set_policy(json!({ "allowed_commands": rest }), cx);
                    })))
            });
            div().flex().flex_col().items_end().gap(u(sp::S4)).child(chips).children(confirm).into_any_element()
        };

        block(
            "Ce que Zyvro fait seul",
            [
                ui::setting_row(
                    "Sessions autonomes",
                    Some("Seules les actions à risque te reviennent : publier, installer, sortir de leur dossier.".into()),
                    free,
                ),
                ui::setting_row(
                    "Fusionner les tâches vertes",
                    Some("Vérifications passées et relecture de Codex approuvée ; sinon tu relis chaque tâche.".into()),
                    merge,
                ),
                ui::setting_row("Sessions en même temps", Some(sessions_hint.into()), sessions),
                ui::setting_row("Mettre les agents en pause", Some("Quand un abonnement atteint ce seuil, jusqu’à sa réinitialisation.".into()), pause),
                ui::setting_row(
                    "Commandes autorisées",
                    Some("Lancées sans te demander ; « Toujours dans ce projet » en ajoute une.".into()),
                    allowed,
                ),
            ],
        )
    }

    /// Le zoom de l'interface : les mêmes actions que Ctrl +, Ctrl − et Ctrl 0.
    fn render_appearance(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let percent = self.zoom.percent();
        let reset = if percent == 100 {
            ui::button_disabled("zoom-reset", "100 %", ButtonKind::Ghost, true)
        } else {
            ui::button("zoom-reset", "100 %", ButtonKind::Ghost, None, true).on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomReset, w, cx)))
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(u(sp::S2))
            .child(ui::icon_button("zoom-out", IconName::Minus, "Réduire (Ctrl −)").on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomOut, w, cx))))
            .child(
                div()
                    .min_w(u(ZOOM_VALUE_W))
                    .flex()
                    .justify_center()
                    .text_size(u(text::BASE))
                    .font_weight(FontWeight::MEDIUM)
                    .font_features(theme::tabular())
                    .child(format!("{percent} %")),
            )
            .child(ui::icon_button("zoom-in", IconName::Plus, "Agrandir (Ctrl +)").on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomIn, w, cx))))
            .child(div().w(u(sp::S2)))
            .child(reset);
        block("Apparence", [ui::setting_row("Zoom de l’interface", Some("Ctrl + et Ctrl − ; Ctrl 0 revient à 100 %.".into()), controls)])
    }

    /// Où vit le projet.
    fn render_project_info(&mut self) -> impl IntoElement + use<> {
        let root = self.engine.root().display().to_string();
        let replay = self.engine.replay();
        let archived = self.engine.read(|s| s.archived);
        let archived_text = if archived.tasks + archived.decisions == 0 {
            "Rien encore : le travail terminé quitte la mémoire au bout d’une semaine, et reste dans le journal.".to_owned()
        } else {
            format!(
                "{}, {} et {} terminées : hors mémoire, toujours dans le journal.",
                ui::plural(archived.tasks as usize, "tâche"),
                ui::plural(archived.decisions as usize, "décision"),
                ui::plural(archived.intents as usize, "intention")
            )
        };
        block(
            "Projet",
            [
                ui::info_row("Dossier", ui::path_text(root.clone())),
                ui::info_row(
                    "Journal",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .child(ui::path_text(format!("{root}{SEP}.zyvro{SEP}events.jsonl")))
                        .child(info(format!(
                            "{} {} au démarrage.",
                            ui::plural(replay.events as usize, "événement"),
                            ui::plural_word(replay.events as usize, "rejoué")
                        ))),
                ),
                ui::info_row("Archives", info(archived_text)),
                ui::info_row(
                    "Serveur MCP",
                    div().flex().flex_col().gap(u(sp::S1)).child(ui::path_text(self.mcp.url())).child(info("Un agent extérieur s’y branche pour travailler avec Zyvro.")),
                ),
            ],
        )
    }

    /// Comment les agents sont lancés.
    fn render_agents_info(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let config = self.agents.config();
        let paused = self.agents.paused();
        let launches = ui::switch("agents-running", !paused)
            .tooltip(ui::tooltip(if paused { "Suspendus" } else { "Actifs" }))
            .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAgents, w, cx)));
        let sessions = if self.agents.sessions_possible() {
            let imposed = if config.max_sessions.is_some() { " (imposé par ZYVRO_MAX_SESSIONS)" } else { "" };
            let free = zyvro_engine::memory::available_mb().map_or_else(String::new, |mb| format!(" ; {} de mémoire libre", zyvro_engine::memory::format_mb(mb)));
            info(format!("{} au plus en même temps{imposed}{free}, modèle {}.", self.agents.max_sessions(), config.session_model))
        } else {
            info("Désactivées : ce dossier n’est pas un dépôt Git, et chaque session travaille dans son propre dossier de travail.")
        };
        let review = if config.cross_review {
            "Codex relit chaque tâche avant sa fusion, en lecture seule ; ses remarques repartent à la session (2 tours au plus), puis tu tranches."
        } else {
            "Désactivée (ZYVRO_REVIEW=off) : tu relis seul."
        };
        let permissions = if self.engine.read(|s| s.policy.autonomous) {
            "Sessions autonomes : seules les actions à risque te reviennent, dans le fil de l’intention."
        } else {
            "Modifications de fichiers et commits acceptés dans le dossier de travail, plus les commandes autorisées ; le reste te revient dans le fil de l’intention."
        };
        let after_merge = self.engine.read(|s| match &s.main_check {
            None => info("Pas encore lancée.").into_any_element(),
            Some(m) => {
                let r = &m.run.results[0];
                let verdict = if m.reverted_by.is_some() { format!("{}, fusion annulée", r.status.label()) } else { r.status.label().to_owned() };
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S1))
                    .child(info(format!(
                        "{} après la fusion de {} dans {}, en {}.",
                        ui::capitalize(&verdict),
                        m.task,
                        m.into,
                        zyvro_core::text::format_duration(r.duration_ms)
                    )))
                    .child(ui::path_text(r.command.clone()))
                    .into_any_element()
            }
        });
        block(
            "Agents",
            [
                ui::setting_row("Lancements", Some("Suspendus : ceux qui travaillent finissent, aucun autre ne part.".into()), launches),
                ui::info_row(
                    "Manager",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .child(info("Codex, en lecture seule ; ses outils Zyvro sont approuvés d’avance."))
                        .child(ui::path_text(format!("{} exec", config.codex))),
                ),
                ui::info_row("Sessions", sessions),
                ui::info_row(
                    "Emplacements",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .child(info(format!(
                            "{} de travail gardés d’une tâche à l’autre avec leurs builds : seul ce qui change est recompilé (ZYVRO_SLOTS).",
                            ui::plural(self.agents.slots(), "dossier")
                        )))
                        .child(ui::path_text(format!(".zyvro{SEP}worktrees{SEP}slot-1…"))),
                ),
                ui::info_row("Relecture", info(review)),
                ui::info_row("Permissions", info(permissions)),
                ui::info_row("Vérifications", info(format!("{} au plus par commande, une tâche à la fois.", ui::plural((config.check_timeout.as_secs() / 60) as usize, "minute")))),
                ui::info_row("Après fusion", after_merge),
                ui::info_row(
                    "Variables d’environnement",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S1))
                        .child(ui::path_text(
                            "ZYVRO_MAX_SESSIONS, ZYVRO_SLOTS, ZYVRO_SESSION_MODEL, ZYVRO_AGENTS=off, ZYVRO_REVIEW=off, ZYVRO_CHECK_TIMEOUT, ZYVRO_CODEX, ZYVRO_CLAUDE",
                        ))
                        .child(info("Lues au démarrage ; ZYVRO_CHECK_TIMEOUT est en minutes.")),
                ),
            ],
        )
    }
}
