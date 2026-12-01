//! Les vérifications du projet, modifiables depuis les Réglages. Même effet
//! que l'outil `zyvro_checks_set`, réservé à l'humain : ces commandes
//! exécutent le code écrit par les sessions.

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FontWeight, Subscription, Window, div, relative};
use serde_json::json;
use zyvro_core::checks::Checks;
use zyvro_core::tools;
use zyvro_core::work::GateKind;
use zyvro_core::Actor;
use zyvro_engine::checks::detect_in;

use crate::actions as act;
use crate::screens::section_title;
use crate::theme::{self, FONT_MONO, Tone, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::Workspace;

pub(crate) struct ChecksForm {
    fields: Vec<(GateKind, Entity<InputState>)>,
    /// Le champ qui a le clavier : pendant ce temps, les raccourcis à lettres se taisent.
    focused: Option<GateKind>,
    _subscriptions: Vec<Subscription>,
}

impl ChecksForm {
    pub(crate) fn typing(&self) -> bool {
        self.focused.is_some()
    }
}

fn field_label(gate: GateKind) -> &'static str {
    match gate {
        GateKind::Build => "Build",
        GateKind::Tests => "Tests",
        GateKind::Format => "Format",
        _ => "Après fusion",
    }
}

fn example(gate: GateKind) -> &'static str {
    match gate {
        GateKind::Build => "cargo build, npm run build",
        GateKind::Tests => "cargo test, npm test",
        GateKind::Format => "cargo fmt --check, npm run lint",
        _ => "cargo xtask gate --workspace, sur la branche de Zyvro après chaque fusion",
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
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(format!("Aucune — par exemple {}", example(gate)))
                    .default_value(value.unwrap_or_default())
            });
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
        self.checks_form = Some(ChecksForm { fields, focused: None, _subscriptions: subscriptions });
    }

    fn set_focused(&mut self, gate: Option<GateKind>) {
        if let Some(form) = self.checks_form.as_mut() {
            form.focused = gate;
        }
    }

    /// Les commandes telles qu'écrites dans le formulaire.
    fn form_checks(&self, cx: &Context<Self>) -> Option<Checks> {
        let form = self.checks_form.as_ref()?;
        let value = |gate: GateKind| {
            form.fields.iter().find(|(g, _)| *g == gate).map(|(_, input)| input.read(cx).value().to_string())
        };
        Some(Checks { build: value(GateKind::Build), tests: value(GateKind::Tests), format: value(GateKind::Format), after_merge: value(GateKind::Merge) }.normalized())
    }

    fn save_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(checks) = self.form_checks(cx) else { return };
        let input = json!({ "build": checks.build, "tests": checks.tests, "format": checks.format });
        match self.engine.call(&Actor::Human, tools::CHECKS_SET, input) {
            Ok(_) => {
                // La proposition de Zyvro, si elle attendait encore, n'a plus lieu d'être.
                let proposals: Vec<_> = self.engine.read(|s| {
                    s.open_decisions().filter(|d| d.actions.iter().any(|a| a.id == "use/checks")).map(|d| d.id).collect()
                });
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

    /// Remplit le formulaire avec ce que Zyvro devine dans le dépôt, sans enregistrer.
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
            (_, true) => ("Non enregistré", Some(Tone::Attention)),
            (None, false) => ("Pas encore choisies", None),
            (Some(c), false) if c.is_empty() => ("Aucune", None),
            (Some(_), false) => ("Enregistrées", Some(Tone::Success)),
        };
        div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .child(section_title("Vérifications du projet", None))
                    .child(ui::pill(status.0, status.1, true)),
            )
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
                    .child(
                        div()
                            .px(u(16.))
                            .py(u(12.))
                            .border_b_1()
                            .border_color(theme::border_subtle())
                            .text_size(u(12.))
                            .line_height(relative(1.5))
                            .text_color(theme::text_secondary())
                            .child("Zyvro les lance lui-même sur la branche de chaque tâche, avant toute relecture ; les sessions peuvent aussi les lancer sans te demander. Elles exécutent le code écrit par les sessions. Un champ vide : pas de vérification de ce type. Dans un workspace Rust, {packages} devient les crates touchées par la tâche (-p a -p b), ou --workspace si sa configuration change ; la commande n’est pas lancée si aucune crate n’est touchée."),
                    )
                    .children(form.fields.iter().map(|(gate, input)| {
                        let focused = form.focused == Some(*gate);
                        div()
                            .flex()
                            .items_center()
                            .gap(u(16.))
                            .px(u(16.))
                            .min_h(u(44.))
                            .border_b_1()
                            .border_color(theme::border_subtle())
                            .child(
                                div()
                                    .w(u(120.))
                                    .flex_none()
                                    .text_size(u(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(field_label(*gate)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(u(10.))
                                    .py(u(6.))
                                    .rounded(u(6.))
                                    .bg(gpui_kit::rgb(0x0A0B0F))
                                    .border_1()
                                    .border_color(if focused { theme::focus_ring() } else { theme::border_default() })
                                    .font_family(FONT_MONO)
                                    .text_size(u(12.))
                                    .child(Input::new(input)),
                            )
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .px(u(16.))
                            .py(u(12.))
                            .child(div().flex_1().text_size(u(11.)).text_color(theme::text_tertiary()).child("Entrée pour enregistrer, Échap pour quitter le champ"))
                            .child(
                                ui::button("checks-detect", "Proposer d’après le dépôt", ButtonKind::Ghost, None, true)
                                    .on_click(cx.listener(|this, _, w, cx| this.propose_from_repo(w, cx))),
                            )
                            .child(
                                ui::button("checks-save", "Enregistrer", ButtonKind::Primary, None, true)
                                    .on_click(cx.listener(|this, _, w, cx| this.save_checks(w, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}
