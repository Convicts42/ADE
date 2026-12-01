//! « Donner une intention » (Ctrl N) : le point de départ de tout travail.

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, EventEmitter, FontWeight, Subscription, Window, div, relative};
use zyvro_core::IconName;

use crate::actions as act;
use crate::theme::{self, Tone, u};
use crate::ui::{self, ButtonKind};

pub enum IntentEvent {
    Submit(String),
    Close,
}

pub struct IntentDialog {
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

impl EventEmitter<IntentEvent> for IntentDialog {}

impl IntentDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 12)
                .placeholder("Ce que tu veux obtenir, en langage courant. Par exemple : « Charger les mips à la demande sans bloquer le rendu. »")
        });
        // Ctrl Entrée : le champ émet « Entrée secondaire ».
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                this.submit(cx);
            }
        });
        Self { input, _subscription: subscription }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if !text.is_empty() {
            cx.emit(IntentEvent::Submit(text));
        }
    }
}

impl Render for IntentDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.input.read(cx).value().trim().is_empty();
        div()
            .id("intent-dialog")
            .key_context("IntentDialog")
            .occlude()
            .on_action(cx.listener(|_, _: &act::Close, _, cx| cx.emit(IntentEvent::Close)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .w(u(640.))
            .max_w_full()
            .flex()
            .flex_col()
            .rounded(u(12.))
            .bg(theme::bg_raised())
            .border_1()
            .border_color(theme::border_default())
            .shadow_2xl()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(u(12.))
                    .px(u(18.))
                    .pt(u(18.))
                    .child(ui::tile(IconName::Sparkle, 32., 20., Some(Tone::Accent)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(u(4.))
                            .child(div().text_size(u(15.)).font_weight(FontWeight::SEMIBOLD).child("Donner une intention"))
                            .child(
                                div()
                                    .text_size(u(12.))
                                    .line_height(relative(1.5))
                                    .text_color(theme::text_secondary())
                                    .child("L’agent chef la découpera en tâches réparties entre des agents parallèles. Tu ne seras sollicité que pour les décisions qui te reviennent."),
                            ),
                    ),
            )
            .child(
                div()
                    .mx(u(18.))
                    .mt(u(14.))
                    .px(u(12.))
                    .py(u(10.))
                    .rounded(u(6.))
                    .bg(gpui_kit::rgb(0x0A0B0F))
                    .border_1()
                    .border_color(theme::focus_ring())
                    .text_size(u(13.))
                    .line_height(relative(1.5))
                    .child(Textarea::new(&self.input)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .px(u(18.))
                    .py(u(14.))
                    .child(div().flex_1().text_size(u(11.)).text_color(theme::text_tertiary()).child("Entrée pour aller à la ligne"))
                    .child(
                        ui::button("intent-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(IntentEvent::Close))),
                    )
                    .child(
                        ui::button("intent-submit", "Envoyer au manager", ButtonKind::Primary, Some("Ctrl ⏎"), false)
                            .when(empty, |b| b.opacity(0.45))
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
