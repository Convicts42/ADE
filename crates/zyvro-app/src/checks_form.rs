//! Les vérifications du projet, modifiables depuis les Réglages. Même effet
//! que l'outil `zyvro_checks_set`, réservé à l'humain : ces commandes
//! exécutent le code écrit par les sessions.

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window, div, relative};
use serde_json::json;
use zyvro_core::Actor;
use zyvro_core::checks::Checks;
use zyvro_core::tools;
use zyvro_core::work::GateKind;
use zyvro_engine::checks::detect_in;

use crate::actions as act;
use crate::theme::{self, Tone, leading, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

/// L'état des Réglages qui ne vit pas dans le moteur : le formulaire des
/// vérifications, et la commande autorisée dont le retrait attend sa confirmation.
pub(crate) struct ChecksForm {
    fields: Vec<(GateKind, Entity<InputState>)>,
    /// Le champ qui a le clavier : pendant ce temps, les raccourcis à lettres se taisent.
    focused: Option<GateKind>,
    /// Commande autorisée à retirer, après confirmation.
    pub(crate) removing: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ChecksForm {
    pub(crate) fn typing(&self) -> bool {
        self.focused.is_some()
    }
}

/// Largeur sous laquelle un champ passe à la ligne : deux par ligne d'ordinaire.
const FIELD_MIN_W: f32 = 360.;

fn field_label(gate: GateKind) -> &'static str {
    match gate {
        GateKind::Build => "Compilation",
        GateKind::Tests => "Tests",
        GateKind::Format => "Format",
        _ => "Après fusion",
    }
}

fn field_help(gate: GateKind) -> &'static str {
    match gate {
        GateKind::Build => "Par exemple : cargo build, npm run build.",
        GateKind::Tests => "Par exemple : cargo test, npm test.",
        GateKind::Format => "Par exemple : cargo fmt --check, npm run lint.",
        _ => "Sur la branche d’Atlas Editor, après chaque fusion ; par exemple : cargo xtask gate --workspace.",
    }
}

impl Workspace {
    /// Prépare le formulaire avec les commandes enregistrées.
    pub(crate) fn open_checks_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.checks_form.is_some() {
            return;
        }
        let current = self.engine.read(|s| s.checks.clone()).unwrap_or_default();
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for (gate, value) in [(GateKind::Build, current.build), (GateKind::Tests, current.tests), (GateKind::Format, current.format), (GateKind::Merge, current.after_merge)] {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Vide : pas de vérification").default_value(value.unwrap_or_default()));
            subscriptions.push(cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Focus => this.set_focused(Some(gate)),
                    InputEvent::Blur => this.set_focused(None),
                    InputEvent::PressEnter { .. } => this.save_checks(window, cx),
                    _ => {}
                }
                cx.notify();
            }));
            fields.push((gate, input));
        }
        self.checks_form = Some(ChecksForm { fields, focused: None, removing: None, _subscriptions: subscriptions });
    }

    pub(crate) fn set_focused(&mut self, gate: Option<GateKind>) {
        if let Some(form) = self.checks_form.as_mut() {
            form.focused = gate;
        }
    }

    /// Demande la confirmation du retrait d'une commande autorisée (`None` : annule).
    pub(crate) fn arm_command_removal(&mut self, command: Option<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.checks_form.as_mut() {
            form.removing = command;
        }
        cx.notify();
    }

    /// Le formulaire diffère de ce qui est enregistré : le quitter ne doit pas le perdre.
    pub(crate) fn checks_form_dirty(&self, cx: &Context<Self>) -> bool {
        let saved = self.engine.read(|s| s.checks.clone().unwrap_or_default().normalized());
        self.form_checks(cx).is_some_and(|form| form != saved)
    }

    /// Les commandes telles qu'écrites dans le formulaire.
    fn form_checks(&self, cx: &Context<Self>) -> Option<Checks> {
        let form = self.checks_form.as_ref()?;
        let value = |gate: GateKind| form.fields.iter().find(|(g, _)| *g == gate).map(|(_, input)| input.read(cx).value().to_string());
        Some(Checks { build: value(GateKind::Build), tests: value(GateKind::Tests), format: value(GateKind::Format), after_merge: value(GateKind::Merge) }.normalized())
    }

    fn save_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(checks) = self.form_checks(cx) else { return };
        let input = json!({ "build": checks.build, "tests": checks.tests, "format": checks.format, "after_merge": checks.after_merge });
        match self.engine.call(&Actor::Human, tools::CHECKS_SET, input) {
            Ok(_) => {
                // La proposition d'Atlas Editor, si elle attendait encore, n'a plus lieu d'être.
                let proposals: Vec<_> =
                    self.engine.read(|s| s.open_decisions().filter(|d| d.actions.iter().any(|a| a.id == "use/checks")).map(|d| d.id).collect());
                for id in proposals {
                    self.engine.expire(id, "Remplacée par tes réglages.");
                }
                let text = if checks.is_empty() {
                    "Aucune : les sessions déclarent elles-mêmes build et tests.".to_owned()
                } else {
                    checks.commands().iter().map(|(_, c)| *c).collect::<Vec<_>>().join(" · ")
                };
                self.notify("Vérifications enregistrées", &text, cx);
            }
            Err(e) => self.notify("Vérifications refusées", &e.to_string(), cx),
        }
        // Le champ rend le clavier à la fenêtre.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Remplit le formulaire avec ce qu'Atlas Editor devine dans le dépôt, sans enregistrer.
    fn propose_from_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let detected = detect_in(self.engine.root());
        let Some(form) = self.checks_form.as_ref() else { return };
        for (gate, input) in &form.fields {
            let value = match gate {
                GateKind::Build => detected.build.clone(),
                GateKind::Tests => detected.tests.clone(),
                GateKind::Format => detected.format.clone(),
                // Rien n'est deviné pour après fusion : la valeur saisie reste.
                _ => Some(input.read(cx).value().to_string()),
            };
            input.update(cx, |input, cx| input.set_value(value.unwrap_or_default(), window, cx));
        }
        if detected.is_empty() {
            self.notify("Rien de reconnu dans le dépôt", "Ni Cargo, ni npm, ni Go, ni pytest : écris les commandes toi-même.", cx);
        }
        cx.notify();
    }

    pub(crate) fn render_checks_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let saved = self.engine.read(|s| s.checks.clone());
        let written = self.form_checks(cx);
        let Some(form) = self.checks_form.as_ref() else { return div().into_any_element() };
        let changed = written.as_ref() != Some(&saved.clone().unwrap_or_default());
        let status = match (&saved, changed) {
            (_, true) => ("Non enregistrées", Some(Tone::Attention)),
            (None, false) => ("Pas encore choisies", None),
            (Some(c), false) if c.is_empty() => ("Aucune", None),
            (Some(_), false) => ("Enregistrées", Some(Tone::Success)),
        };
        let save = if changed {
            ui::button("checks-save", "Enregistrer", ButtonKind::Primary, None, false).on_click(cx.listener(|this, _, w, cx| this.save_checks(w, cx)))
        } else {
            ui::button_disabled("checks-save", "Enregistrer", ButtonKind::Primary, false)
        };
        div()
            .flex()
            .flex_col()
            .gap(u(sp::S5))
            .child(div().flex().items_center().justify_between().gap(u(sp::S5)).child(ui::label("Vérifications du projet")).child(ui::pill(status.0, status.1, true)))
            .child(
                ui::card()
                    .id("checks-form")
                    .key_context("ChecksForm")
                    .on_action(cx.listener(|this, _: &act::Close, window, cx| {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .px(u(sp::S8))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(u(sp::S2))
                            .pt(u(sp::S7))
                            .text_size(u(text::BASE))
                            .line_height(relative(leading::NORMAL))
                            .text_color(theme::text_secondary())
                            .child("Atlas Editor les lance sur la branche de chaque tâche, avant toute relecture ; elles exécutent le code écrit par les sessions.")
                            .child(ui::meta(
                                "Dans une commande Rust, {packages} devient les crates que la tâche touche (-p a -p b), ou --workspace si la configuration change.",
                            )),
                    )
                    .child(div().flex().flex_wrap().gap_x(u(sp::S8)).gap_y(u(sp::S7)).py(u(sp::S8)).children(form.fields.iter().map(|(gate, input)| {
                        let focused = form.focused == Some(*gate);
                        div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::field(
                            field_label(*gate),
                            ui::input_frame(focused, false)
                                .bg(theme::bg_inset())
                                .shadow(Vec::new())
                                .px(u(sp::S5))
                                .py(u(sp::S4))
                                .font_family(theme::font_mono())
                                .text_size(u(text::SM))
                                .child(Input::new(input)),
                            Some(field_help(*gate).into()),
                            None,
                        ))
                    })))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(u(sp::S4))
                            .py(u(sp::S6))
                            .border_t_1()
                            .border_color(theme::edge_light())
                            .child(div().flex_1().min_w(u(FIELD_MIN_W)).child(ui::meta("Entrée enregistre ; Échap quitte le champ.")))
                            .child(
                                ui::button("checks-detect", "Proposer d’après le dépôt", ButtonKind::Ghost, None, false)
                                    .on_click(cx.listener(|this, _, w, cx| this.propose_from_repo(w, cx))),
                            )
                            .child(save),
                    ),
            )
            .into_any_element()
    }
}
