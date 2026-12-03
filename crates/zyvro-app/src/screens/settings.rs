//! Réglages : ce qu'Atlas Editor fait seul, les vérifications du projet,
//! l'apparence, les raccourcis, où vit le projet et comment les agents sont lancés.

use std::path::MAIN_SEPARATOR as SEP;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, SharedString, div, relative};
use serde_json::{Value, json};
use zyvro_core::cost::Provider;
use zyvro_core::models::{Effort, ModelTier};
use zyvro_core::policy::Policy;
use zyvro_core::{Action, Actor, IconName, tools};

use super::{Page, info, rows_card, section, setting};
use crate::theme::{self, Tone, leading, radius, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// Les seuils de pause proposés.
const PAUSES: [u8; 4] = [80, 90, 95, 100];
/// La valeur du zoom (« 125 % ») ne fait pas bouger les boutons voisins.
const ZOOM_VALUE_W: f32 = 52.;
/// Une colonne de raccourcis ne se serre pas sous cette largeur : deux colonnes à 100 %.
const SHORTCUT_COL_MIN_W: f32 = 360.;

/// Les commandes autorisées passent à la ligne au-delà.
const CHIPS_MAX_W: f32 = 560.;

/// « puis » entre deux touches : un accord à deux temps (« G puis M »).
const THEN: &str = "puis";

/// Tous les raccourcis de l'app, par famille : ce qu'ils font, puis leurs touches.
/// Un raccourci : ce qu'il fait, puis ses touches.
type Shortcut = (&'static str, &'static [&'static str]);

const SHORTCUTS: [(&str, &[Shortcut]); 4] = [
    (
        "Aller",
        &[
            ("Palette de commandes", &["Ctrl", "K"]),
            ("Nouvelle intention", &["Ctrl", "N"]),
            ("Maintenant", &["G", THEN, "N"]),
            ("Feuille de route", &["G", THEN, "F"]),
            ("Mémoire", &["G", THEN, "M"]),
            ("Coûts", &["G", THEN, "C"]),
            ("Réglages", &["Ctrl", ","]),
            ("Intention précédente, suivante", &["↑", "↓"]),
            ("Menu de l’application", &["Alt"]),
        ],
    ),
    (
        "Décider et écrire",
        &[
            ("Répondre à la décision ouverte", &["A", "R", "1", "2"]),
            ("Voir le diff d’une revue", &["O"]),
            ("Envoyer au manager", &["Entrée"]),
            ("Aller à la ligne", &["Maj", "Entrée"]),
            ("Chercher dans la Mémoire", &["Ctrl", "F"]),
            ("Fermer, quitter un champ", &["Échap"]),
        ],
    ),
    (
        "Projets",
        &[
            ("Ouvrir un projet", &["Ctrl", "O"]),
            ("Projet suivant", &["Contrôle", "Tab"]),
            ("Projet précédent", &["Contrôle", "Maj", "Tab"]),
            ("Aller au projet n", &["Ctrl", "1…8"]),
        ],
    ),
    ("Apparence", &[("Agrandir", &["Ctrl", "+"]), ("Réduire", &["Ctrl", "−"]), ("Taille normale", &["Ctrl", "0"])]),
];

/// Une valeur d'information : texte courant, qui passe à la ligne.
fn plain(t: impl Into<SharedString>) -> Div {
    div().child(t.into())
}

/// Les touches d'un raccourci : « Ctrl K », « G puis M ».
fn keys(keys: &'static [&'static str]) -> Div {
    div().flex().flex_none().items_center().gap(u(sp::S2)).children(keys.iter().map(|k| {
        if *k == THEN {
            div().px(u(sp::S1)).text_size(u(text::XS)).text_color(theme::text_disabled()).child(*k).into_any_element()
        } else {
            ui::kbd(k.to_string()).into_any_element()
        }
    }))
}

/// Les onglets des Réglages : une famille de réglages chacun, plutôt qu'une
/// longue page où il faut tout parcourir.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Agents,
    Autonomy,
    Git,
    Appearance,
    Project,
}

impl SettingsTab {
    const ALL: [Self; 5] = [Self::Agents, Self::Autonomy, Self::Git, Self::Appearance, Self::Project];

    /// Son nom sur le disque.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Autonomy => "autonomy",
            Self::Git => "git",
            Self::Appearance => "appearance",
            Self::Project => "project",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::Autonomy => "Autonomie",
            Self::Git => "Git et vérifications",
            Self::Appearance => "Apparence",
            Self::Project => "Projet",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Agents => "settings-tab-agents",
            Self::Autonomy => "settings-tab-autonomy",
            Self::Git => "settings-tab-git",
            Self::Appearance => "settings-tab-appearance",
            Self::Project => "settings-tab-project",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Agents => "Qui manage, qui relit, avec quels modèles, combien en même temps et jusqu’où dans tes abonnements.",
            Self::Autonomy => "Ce qu’Atlas Editor et ses sessions font sans te demander : permissions, plans, feuille de route, fusions.",
            Self::Git => "Le dépôt distant et la CI, les vérifications du projet, la branche d’Atlas Editor et ses emplacements de travail.",
            Self::Appearance => "Le zoom, les animations et tous les raccourcis clavier.",
            Self::Project => "Où vit le projet, son journal, et comment les agents sont lancés.",
        }
    }
}

impl Workspace {
    pub(crate) fn render_settings(&mut self, cx: &mut Context<Self>) -> Page {
        let current = self.settings_tab;
        let tabs = div().flex().items_end().gap(u(sp::S9)).border_b_1().border_color(theme::edge_light()).children(SettingsTab::ALL.map(|tab| {
            ui::tab(tab.id(), tab.label(), current == tab, None).on_click(cx.listener(move |this, _, _, cx| {
                this.settings_tab = tab;
                crate::projects::change(|d| d.prefs.settings_tab = Some(tab.name().to_owned()));
                cx.notify();
            }))
        }));
        let body = div().flex().flex_col().gap(u(sp::S11));
        let body = match current {
            SettingsTab::Agents => body.child(self.render_policy(SettingsTab::Agents, cx)),
            SettingsTab::Autonomy => body.child(self.render_policy(SettingsTab::Autonomy, cx)),
            SettingsTab::Git => body.child(self.render_policy(SettingsTab::Git, cx)).child(self.render_checks_form(cx)),
            SettingsTab::Appearance => body.child(self.render_appearance(cx)).child(shortcuts()),
            SettingsTab::Project => body.child(self.render_project_info()).child(self.render_updates(cx)).child(self.render_agents_info()),
        };
        Page::new(div().flex().flex_col().gap(u(sp::S9)).child(tabs).child(body)).summary(current.summary())
    }

    fn set_policy(&mut self, input: Value, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::POLICY_SET, input) {
            Ok(_) => self.notify("Réglages enregistrés", "Atlas Editor les applique dès maintenant.", cx),
            Err(e) => self.notify("Réglages refusés", &e.to_string(), cx),
        }
    }

    /// Ce qu'Atlas Editor fait seul, et jusqu'où : à la place des questions de
    /// routine ; la part de l'onglet ouvert.
    fn render_policy(&mut self, tab: SettingsTab, cx: &mut Context<Self>) -> AnyElement {
        let policy: Policy = self.engine.read(|s| s.policy.clone());
        let removing = self.checks_form.as_ref().and_then(|f| f.removing.clone());
        let (autonomous, auto_merge) = (policy.autonomous, policy.auto_merge);
        let free = ui::switch("policy-free", autonomous)
            .tooltip(ui::tooltip(if autonomous { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "autonomous": !autonomous }), cx)));
        let chain_plans = policy.chain_plans;
        let chain = ui::switch("policy-chain", chain_plans)
            .tooltip(ui::tooltip(if chain_plans { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "chain_plans": !chain_plans }), cx)));
        let chain_roadmap = policy.chain_roadmap;
        let roadmap = ui::switch("policy-roadmap", chain_roadmap)
            .tooltip(ui::tooltip(if chain_roadmap { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "chain_roadmap": !chain_roadmap }), cx)));
        let publish = policy.publish;
        let push = ui::switch("policy-publish", publish)
            .tooltip(ui::tooltip(if publish { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "publish": !publish }), cx)));
        let push_hint = match self.agents.upstream() {
            Some(up) => format!(
                "Quand toutes les tâches d’une intention sont fusionnées, Atlas Editor pousse vers {}/{}{}, et en donne le résultat au manager pour son bilan.",
                up.remote,
                up.branch,
                if up.on_github() { " et suit la CI (GitHub Actions, avec le GitHub CLI connecté)" } else { "" }
            ),
            None => "Ta branche n’a pas de dépôt distant (git push -u origin main) : rien ne part.".to_owned(),
        };
        let merge = ui::switch("policy-merge", auto_merge)
            .tooltip(ui::tooltip(if auto_merge { "Activé" } else { "Désactivé" }))
            .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "auto_merge": !auto_merge }), cx)));
        let pause = ui::segmented(PAUSES.map(|p| {
            ui::segment(SharedString::from(format!("policy-pause-{p}")), if p == 100 { "À la limite".to_owned() } else { format!("{p} %") }, policy.pause_at == p)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "pause_at": p }), cx)))
        }));
        let caps = std::iter::once(0).chain(zyvro_core::budget::CAP_CHOICES);
        let intent_cap = ui::segmented(caps.map(|c| {
            ui::segment(SharedString::from(format!("policy-cap-{c}")), if c == 0 { "Aucun".to_owned() } else { format!("{c} %") }, policy.intent_cap == c)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "intent_cap": c }), cx)))
        }));
        let rate = self.agents.rates().claude;
        let cap_hint = format!(
            "En part de ta semaine Claude, pour chaque nouvelle intention (manager, sessions, relectures). Au plafond, plus aucune session ne part pour elle : tu le relèves, tu livres ce qui est fait ou tu abandonnes. Tu le changes pour une intention dans son fil. {}",
            if rate.measured {
                format!("Mesuré sur ton abonnement : 1 % de la semaine vaut environ {} jetons de Sonnet.", zyvro_core::cost::format_tokens(rate.units_per_percent))
            } else {
                "Atlas Editor mesure ce que vaut 1 % de ta semaine dès qu’il voit ta limite monter ; d’ici là, il l’estime.".to_owned()
            }
        );
        // Codex | Claude, pour un rôle (« manager », « reviewer »).
        let provider_choice = |role: &'static str, current: Provider| {
            ui::segmented([Provider::Codex, Provider::Claude].map(|p| {
                ui::segment(SharedString::from(format!("policy-{role}-{}", p.label())), p.label(), current == p)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ role: p }), cx)))
            }))
        };
        let manager = provider_choice("manager", policy.manager);
        let reviewer = provider_choice("reviewer", policy.reviewer);
        let reviewer_hint = match policy.reviewer {
            Provider::Codex => "Codex, sur ton forfait ChatGPT, relit chaque tâche avant sa fusion, en lecture seule.".to_owned(),
            Provider::Claude => format!(
                "Claude Code ({}), sur ton abonnement Claude, relit chaque tâche avant sa fusion, en lecture seule. Un autre modèle que celui des sessions croise mieux les regards.",
                self.agents.config().reviewer_model
            ),
        };
        let manager_hint = match policy.manager {
            Provider::Codex => "Codex, sur ton forfait ChatGPT : il discute avec toi et découpe le travail. Le changement vaut dès son prochain tour.".to_owned(),
            Provider::Claude => format!(
                "Claude Code ({}), sur ton abonnement Claude comme les sessions : il discute avec toi et découpe le travail. Le changement vaut dès son prochain tour.",
                self.agents.config().manager_model
            ),
        };
        let max_model = ui::segmented(ModelTier::ALL.map(|m| {
            ui::segment(SharedString::from(format!("policy-max-model-{}", m.cli())), m.label(), policy.max_model == m)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "max_model": m }), cx)))
        }));
        let max_effort = ui::segmented(Effort::ALL.map(|e| {
            ui::segment(SharedString::from(format!("policy-max-effort-{}", e.cli())), e.label(), policy.max_effort == e)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "max_effort": e }), cx)))
        }));
        let imposed = self.agents.config().max_sessions;
        let sessions = ui::segmented((1..=zyvro_core::policy::MAX_SESSIONS).map(|n| {
            ui::segment(SharedString::from(format!("policy-sessions-{n}")), n.to_string(), imposed.is_none() && policy.max_sessions == n)
                .on_click(cx.listener(move |this, _, _, cx| this.set_policy(json!({ "max_sessions": n }), cx)))
        }));
        let sessions_hint = match imposed {
            Some(n) => format!("Imposé à {n} par la variable ZYVRO_MAX_SESSIONS."),
            None => format!("Au plus ; moins si la mémoire libre manque (environ {} par session).", zyvro_engine::memory::format_mb(zyvro_engine::memory::SESSION_NEEDS_MB)),
        };

        let commands = policy.allowed_commands.clone();
        let allowed = if commands.is_empty() {
            ui::meta("Aucune pour l’instant.").into_any_element()
        } else {
            let chips = div().flex().flex_wrap().justify_end().gap(u(sp::S3)).children(commands.iter().enumerate().map(|(i, c)| {
                let armed = removing.as_deref() == Some(c.as_str());
                let command = c.clone();
                ui::chip(armed)
                    .child(ui::copyable(SharedString::from(format!("policy-cmd-copy-{i}")), c.clone(), c.clone()))
                    .child(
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
                    .rounded(u(radius::MD))
                    .bg(Tone::Danger.subtle())
                    .child(div().text_size(u(text::SM)).child(format!("Les sessions devront demander avant « {r} ».")))
                    .child(ui::button("policy-cmd-cancel", "Garder", ButtonKind::Ghost, None, true).on_click(cx.listener(|this, _, _, cx| this.arm_command_removal(None, cx))))
                    .child(ui::button("policy-cmd-remove", "Retirer", ButtonKind::Danger, None, true).on_click(cx.listener(move |this, _, _, cx| {
                        this.arm_command_removal(None, cx);
                        this.set_policy(json!({ "allowed_commands": rest }), cx);
                    })))
            });
            div().flex().flex_col().items_end().gap(u(sp::S4)).max_w(u(CHIPS_MAX_W)).child(chips).children(confirm).into_any_element()
        };

        match tab {
            SettingsTab::Agents => {
                let paused = self.agents.paused();
                let launches = ui::switch("agents-running", !paused)
                    .tooltip(ui::tooltip(if paused { "Suspendus" } else { "Actifs" }))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAgents, w, cx)));
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S11))
                    .child(section(
                        "Rôles",
                        None,
                        None,
                        rows_card([
                            setting("Manager", Some(manager_hint.into()), manager),
                            setting("Relecture", Some(reviewer_hint.into()), reviewer),
                            setting(
                                "Modèle des sessions, au plus",
                                Some("Le manager choisit pour chaque tâche (Haiku pour le mécanique, Sonnet pour le courant, Opus pour le difficile) ; jamais au-dessus de ce plafond.".into()),
                                max_model,
                            ),
                            setting(
                                "Effort, au plus",
                                Some("Pour toutes les sessions, le manager et la relecture. Une tâche qui revient repart avec un cran de plus, jusqu’à ce plafond.".into()),
                                max_effort,
                            ),
                        ]),
                    ))
                    .child(section(
                        "Charge",
                        None,
                        None,
                        rows_card([
                            setting("Lancements", Some("Suspendus : ceux qui travaillent finissent, aucun autre ne part.".into()), launches),
                            setting("Sessions en même temps", Some(sessions_hint.into()), sessions),
                            setting("Mettre les agents en pause", Some("Quand un abonnement atteint ce seuil, jusqu’à sa réinitialisation.".into()), pause),
                            setting("Plafond d’une intention", Some(cap_hint.into()), intent_cap),
                        ]),
                    ))
                    .into_any_element()
            }
            SettingsTab::Autonomy => div()
                .flex()
                .flex_col()
                .gap(u(sp::S11))
                .child(section(
                    "Sessions",
                    None,
                    None,
                    rows_card([
                        setting(
                            "Sessions autonomes",
                            Some("Atlas Editor répond seul à leurs demandes, sans jamais te les poser : il refuse ce qui publie (pousser, PR, CI : c’est lui qui le fait), arrête des programmes ou touche au système, accorde le reste. Chaque réponse laisse une trace dans « Maintenant ». Coupé : chaque demande te revient.".into()),
                            free,
                        ),
                        setting("Commandes autorisées", Some("Sans sessions autonomes : lancées sans te demander ; « Toujours dans ce projet » en ajoute une.".into()), allowed),
                        setting(
                            "Chien de garde",
                            Some("Toujours actif. Il arrête une session muette depuis 45 min (un build long ne l’inquiète pas) ou au travail depuis 3 h, un manager muet depuis 20 min, un relecteur depuis 30 min, et retient une tâche relancée 6 fois sans ta réponse. Un plan qui refait du travail fusionné, ou le 5e plan d’affilée sans toi, attend que tu le lances. Chaque intervention est notée dans « Maintenant ».".into()),
                            ui::meta("Actif"),
                        ),
                    ]),
                ))
                .child(section(
                    "Enchaînements",
                    None,
                    None,
                    rows_card([
                        setting("Enchaîner les plans", Some("Tu lances le premier plan d’une intention ; les suivants du manager partent seuls. Tu valides le résultat à la livraison.".into()), chain),
                        setting(
                            "Enchaîner la feuille de route",
                            Some("Quand rien n’est en cours, Atlas Editor ouvre l’intention du prochain jalon « Maintenant » jamais commencé et dont les dépendances sont atteintes. Tu lances toujours son plan.".into()),
                            roadmap,
                        ),
                        setting("Fusionner les tâches vertes", Some("Vérifications passées et relecture croisée approuvée ; sinon tu relis chaque tâche.".into()), merge),
                    ]),
                ))
                .into_any_element(),
            _ => self.render_git_settings(push.into_any_element(), push_hint).into_any_element(),
        }
    }

    /// Le dépôt distant, la branche d'Atlas Editor, ses emplacements et la
    /// vérification après fusion (le formulaire des vérifications suit).
    fn render_git_settings(&mut self, push: AnyElement, push_hint: String) -> impl IntoElement + use<> {
        let remote = match self.agents.upstream() {
            Some(up) => div().flex().flex_col().gap(u(sp::S2)).child(plain(format!("{}/{}", up.remote, up.branch))).child(ui::copy_path("copy-remote", up.url)),
            None => plain("Aucun : ta branche ne suit pas de dépôt distant."),
        };
        let branch = self.snapshot.branch.clone().unwrap_or_else(|| "Ta branche".to_owned());
        let follow = match self.agents.main_follow() {
            None | Some(zyvro_engine::git::Follow::UpToDate) | Some(zyvro_engine::git::Follow::Advanced(_)) => format!("{branch} a tout le travail d’Atlas Editor."),
            Some(zyvro_engine::git::Follow::Dirty(n)) => format!("{} attendent que ton dossier soit propre.", ui::plural(n as usize, "commit")),
            Some(zyvro_engine::git::Follow::Diverged(_)) => format!("Tu as commité sur {branch} : Atlas Editor intègre ton travail d’abord."),
            Some(zyvro_engine::git::Follow::Detached) => "Ton dossier n’est sur aucune de tes branches.".to_owned(),
            Some(zyvro_engine::git::Follow::Failed(e)) => format!("{branch} n’a pas pu suivre : {e}"),
        };
        let after_merge = self.engine.read(|s| match &s.main_check {
            None => plain("Pas encore lancée.").into_any_element(),
            Some(m) => {
                let r = &m.run.results[0];
                let verdict = if m.reverted_by.is_some() { format!("{}, fusion annulée", r.status.label()) } else { r.status.label().to_owned() };
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S2))
                    .child(plain(format!(
                        "{} après la fusion de {} dans {}, en {}.",
                        ui::capitalize(&verdict),
                        m.task,
                        m.into,
                        zyvro_core::text::format_duration(r.duration_ms)
                    )))
                    .child(ui::copy_path("copy-after-merge", r.command.clone()))
                    .into_any_element()
            }
        });
        section(
            "Dépôt",
            None,
            None,
            rows_card([
                setting("Pousser et suivre la CI", Some(push_hint.into()), push),
                info("Dépôt distant", remote),
                info(
                    "Branche d’Atlas Editor",
                    div().flex().flex_col().gap(u(sp::S2)).child(plain(format!("Les tâches y sont fusionnées et vérifiées, hors de ton dossier ; {branch} la suit par avance rapide. {follow}"))).child(ui::path_text("zyvro/integration")),
                ),
                info(
                    "Emplacements",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S2))
                        .child(plain(format!(
                            "{} de travail gardés d’une tâche à l’autre avec leurs builds : seul ce qui change est recompilé (ZYVRO_SLOTS).",
                            ui::plural(self.agents.slots(), "dossier")
                        )))
                        .child(ui::path_text(format!(".zyvro{SEP}worktrees{SEP}slot-1…"))),
                ),
                info("Dernière vérification après fusion", after_merge),
            ]),
        )
    }

    /// Le zoom de l'interface (les mêmes actions que Ctrl +, Ctrl − et Ctrl 0)
    /// et les animations.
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(u(sp::S1))
                    .rounded(u(radius::MD))
                    .bg(theme::bg_inset())
                    .child(ui::icon_button("zoom-out", IconName::Minus, crate::platform::keys_in_text("Réduire (Ctrl −)")).on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomOut, w, cx))))
                    .child(
                        div()
                            .min_w(u(ZOOM_VALUE_W))
                            .flex()
                            .justify_center()
                            .font_family(theme::font_mono())
                            .text_size(u(text::SM))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{percent} %")),
                    )
                    .child(ui::icon_button("zoom-in", IconName::Plus, crate::platform::keys_in_text("Agrandir (Ctrl +)")).on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomIn, w, cx)))),
            )
            .child(reset);
        let reduced = ui::reduce_motion();
        let motion = ui::switch("reduce-motion", reduced).tooltip(ui::tooltip(if reduced { "Activé" } else { "Désactivé" })).on_click(cx.listener(move |_, _, _, cx| {
            ui::set_reduce_motion(!reduced);
            crate::projects::change(|d| d.prefs.reduce_motion = !reduced);
            cx.refresh_windows();
        }));
        section(
            "Affichage",
            None,
            None,
            rows_card([
                setting("Zoom de l’interface", Some(crate::platform::keys_in_text("Ctrl + et Ctrl − ; Ctrl 0 revient à 100 %.").into()), controls),
                setting(
                    "Réduire les animations",
                    Some("Les points « en cours » et les agents en direct cessent de pulser ; l’état reste lisible à sa forme et à sa couleur.".into()),
                    motion,
                ),
            ]),
        )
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
        let url = self.mcp.url();
        section(
            "Projet",
            None,
            Some("Clique un chemin pour le copier".into()),
            rows_card([
                info("Dossier", ui::copy_path("copy-root", root.clone())),
                info(
                    "Journal",
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S2))
                        .child(ui::copy_path("copy-journal", format!("{root}{SEP}.zyvro{SEP}events.jsonl")))
                        .child(plain(format!("{} {} au démarrage.", ui::plural(replay.events as usize, "événement"), ui::plural_word(replay.events as usize, "rejoué")))),
                ),
                info("Archives", plain(archived_text)),
                info(
                    "Serveur MCP",
                    div().flex().flex_col().gap(u(sp::S2)).child(ui::copy_path("copy-mcp", url)).child(plain("Un agent extérieur s’y branche pour travailler avec Atlas Editor.")),
                ),
            ]),
        )
    }

    /// La version d'Atlas Editor et ses mises à jour, depuis les releases GitHub.
    fn render_updates(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = crate::updater::state();
        let action = match &state {
            crate::updater::UpdateState::Ready(v) => ui::button("update-restart", format!("Installer {v} et redémarrer"), ButtonKind::Primary, None, true)
                .on_click(cx.listener(|this, _, _, cx| this.restart_for_update(cx)))
                .into_any_element(),
            crate::updater::UpdateState::Off(_) | crate::updater::UpdateState::Checking | crate::updater::UpdateState::Downloading(_) => {
                ui::button_disabled("update-check", "Vérifier maintenant", ButtonKind::Secondary, true).into_any_element()
            }
            _ => ui::button("update-check", "Vérifier maintenant", ButtonKind::Secondary, None, true)
                .on_click(cx.listener(|this, _, _, cx| {
                    crate::updater::check_now();
                    this.notify("Vérification lancée", "Atlas Editor regarde la dernière release sur GitHub.", cx);
                }))
                .into_any_element(),
        };
        section(
            "Mises à jour",
            None,
            None,
            rows_card([
                info("Version", plain(format!("Atlas Editor {} · releases de {}", crate::updater::CURRENT, crate::updater::REPO))),
                setting("État", Some(state.label().into()), action),
            ]),
        )
    }

    /// Comment les agents sont lancés.
    fn render_agents_info(&mut self) -> impl IntoElement + use<> {
        let config = self.agents.config();
        let sessions = if self.agents.sessions_possible() {
            let imposed = if config.max_sessions.is_some() { " (imposé par ZYVRO_MAX_SESSIONS)" } else { "" };
            let free = zyvro_engine::memory::available_mb().map_or_else(String::new, |mb| format!(" ; {} de mémoire libre", zyvro_engine::memory::format_mb(mb)));
            let model = match &config.session_model {
                Some(m) => format!("modèle {m} imposé par ZYVRO_SESSION_MODEL"),
                None => "modèle et effort choisis par le manager pour chaque tâche".to_owned(),
            };
            plain(format!("{} au plus en même temps{imposed}{free}, {model}.", self.agents.max_sessions()))
        } else {
            plain("Désactivées : ce dossier n’est pas un dépôt Git, et chaque session travaille dans son propre dossier de travail.")
        };
        let review = if config.cross_review {
            let who = match self.engine.read(|s| s.policy.reviewer) {
                Provider::Codex => "Codex".to_owned(),
                Provider::Claude => format!("Claude Code (modèle {})", config.reviewer_model),
            };
            format!("{who} relit chaque tâche avant sa fusion, en lecture seule ; ses remarques repartent à la session (2 tours au plus), puis tu tranches.")
        } else {
            "Désactivée (ZYVRO_REVIEW=off) : tu relis seul.".to_owned()
        };
        let permissions = if self.engine.read(|s| s.policy.autonomous) {
            "Sessions autonomes : Atlas Editor répond seul à toutes leurs demandes (refus de ce qui publie, arrête des programmes ou touche au système ; le reste accordé), avec une trace dans « Maintenant »."
        } else {
            "Modifications de fichiers et commits acceptés dans le dossier de travail, plus les commandes autorisées ; le reste te revient dans le fil de l’intention."
        };
        let (manager_text, manager_command) = match self.engine.read(|s| s.policy.manager) {
            Provider::Codex => ("Codex, en lecture seule ; ses outils Atlas Editor sont approuvés d’avance.".to_owned(), format!("{} exec", config.codex)),
            Provider::Claude => (
                format!("Claude Code, modèle {}, en lecture seule (lire, chercher, Git en lecture) ; ses outils Atlas Editor sont approuvés d’avance.", config.manager_model),
                format!("{} -p --model {}", config.claude, config.manager_model),
            ),
        };
        let env = "ZYVRO_MAX_SESSIONS, ZYVRO_SLOTS, ZYVRO_SESSION_MODEL, ZYVRO_MANAGER_MODEL, ZYVRO_REVIEWER_MODEL, ZYVRO_AGENTS=off, ZYVRO_REVIEW=off, ZYVRO_CHECK_TIMEOUT, ZYVRO_CODEX, ZYVRO_CLAUDE";
        let rows: Vec<AnyElement> = vec![
            info(
                "Manager",
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S2))
                    .child(plain(manager_text))
                    .child(ui::copy_path("copy-manager", manager_command)),
            ),
            info("Sessions", sessions),
            info("Relecture", plain(review)),
            info("Permissions", plain(permissions)),
            info("Vérifications", plain(format!("{} au plus par commande, une tâche à la fois.", ui::plural((config.check_timeout.as_secs() / 60) as usize, "minute")))),
            info(
                "Variables d’environnement",
                div().flex().flex_col().gap(u(sp::S2)).child(ui::copy_path("copy-env", env)).child(plain("Lues au démarrage ; ZYVRO_CHECK_TIMEOUT est en minutes.")),
            ),
        ];
        section("Comment les agents sont lancés", None, None, rows_card(rows))
    }
}

/// « Raccourcis clavier » : tous les raccourcis de l'app, en deux colonnes.
fn shortcuts() -> Div {
    let group = |title: &'static str, items: &'static [Shortcut]| {
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S2))
            .flex_1()
            .min_w(u(SHORTCUT_COL_MIN_W))
            .child(div().pb(u(sp::S3)).child(ui::label(title)))
            .children(items.iter().map(|(what, k)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(sp::S6))
                    .min_h(u(theme::size::CONTROL_SM + sp::S2))
                    .child(div().min_w_0().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(*what))
                    .child(keys(k))
            }))
    };
    let [a, b, c, d] = SHORTCUTS;
    section(
        "Raccourcis clavier",
        None,
        Some("Les lettres d’une décision ne répondent que hors d’un champ de saisie".into()),
        ui::card()
            .flex()
            .flex_wrap()
            .gap_x(u(sp::S12))
            .gap_y(u(sp::S9))
            .px(u(sp::S9))
            .py(u(sp::S8))
            .child(div().flex().flex_col().gap(u(sp::S9)).flex_1().min_w(u(SHORTCUT_COL_MIN_W)).child(group(a.0, a.1)).child(group(c.0, c.1)))
            .child(div().flex().flex_col().gap(u(sp::S9)).flex_1().min_w(u(SHORTCUT_COL_MIN_W)).child(group(b.0, b.1)).child(group(d.0, d.1))),
    )
}
