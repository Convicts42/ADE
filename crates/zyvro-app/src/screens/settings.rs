//! Réglages : où vit le projet, comment les agents sont lancés et comment un
//! agent extérieur s'y branche.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div};

use super::section_title;
use crate::theme::{self, FONT_MONO, u};
use crate::ui;
use crate::workspace::Workspace;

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
            format!("{} au plus en même temps · modèle {} · un worktree Git par tâche", config.max_sessions, config.session_model)
        } else {
            "désactivées : ce dossier n’est pas un dépôt Git (chaque session travaille dans son worktree)".to_owned()
        };
        let agents = [
            ("Lancements", if self.agents.paused() { "suspendus".to_owned() } else { "actifs".to_owned() }),
            ("Manager", format!("{} exec · lecture seule · outils Zyvro approuvés d’avance", config.codex)),
            ("Sessions", sessions),
            (
                "Relecture croisée",
                if config.cross_review {
                    "Codex relit chaque tâche avant toi, en lecture seule ; ses remarques repartent à la session (2 tours au plus), puis tu tranches".to_owned()
                } else {
                    "désactivée (ZYVRO_REVIEW=off) : tu relis seul".to_owned()
                },
            ),
            ("Permissions", "modifications de fichiers et commits acceptés dans le worktree ; le reste passe par Needs you".to_owned()),
            ("Vérifications", format!("{} min au plus par commande, une tâche à la fois", config.check_timeout.as_secs() / 60)),
        ];
        div()
            .flex()
            .flex_col()
            .gap(u(24.))
            .child(block("Projet", &project))
            .child(block("Agents", &agents))
            .child(self.render_checks_form(cx))
            .child(
                div()
                    .text_size(u(12.))
                    .text_color(theme::text_tertiary())
                    .child("Variables d’environnement : ZYVRO_MAX_SESSIONS, ZYVRO_SESSION_MODEL, ZYVRO_AGENTS=off, ZYVRO_REVIEW=off, ZYVRO_CHECK_TIMEOUT (minutes), ZYVRO_CODEX, ZYVRO_CLAUDE."),
            )
            .into_any_element()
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
                .child(div().flex_1().min_w_0().truncate().font_family(FONT_MONO).text_size(u(12.)).child(value.clone()))
        })))
}
