//! ZPalette : Ctrl K. Recherche sans accents, flèches, Entrée, Échap.

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, EventEmitter, FontWeight, ScrollHandle, Subscription, Window, div,
    relative,
};
use zyvro_core::command::{self, Command};
use zyvro_core::{Action, IconName};

use crate::actions as act;
use crate::theme::{self, FONT_MONO, u};
use crate::ui;

pub enum PaletteEvent {
    Run(Action),
    Close,
}

pub struct Palette {
    input: gpui_kit::Entity<InputState>,
    commands: Vec<Command>,
    query: String,
    selected: usize,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(commands: Vec<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Rechercher, commander, rejoindre un agent")
        });
        let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.query = input.read(cx).value().to_string();
                this.selected = 0;
                cx.notify();
            }
        });
        Self {
            input,
            commands,
            query: String::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn shown(&self) -> Vec<&Command> {
        command::search(&self.commands, &self.query)
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.shown().len();
        if count == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        // Index de la ligne dans la liste, en-têtes de groupe compris.
        let row = self.row_index(self.selected);
        self.scroll.scroll_to_item(row);
        cx.notify();
    }

    fn row_index(&self, item: usize) -> usize {
        let shown = self.shown();
        let mut row = 0;
        for (i, cmd) in shown.iter().enumerate() {
            if i == 0 || shown[i - 1].group != cmd.group {
                row += 1;
            }
            if i == item {
                return row;
            }
            row += 1;
        }
        row
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let action = self.shown().get(self.selected).map(|c| c.action);
        if let Some(action) = action {
            cx.emit(PaletteEvent::Run(action));
        }
    }
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown: Vec<Command> = self.shown().into_iter().cloned().collect();
        let count = shown.len();
        let active = self.selected.min(count.saturating_sub(1));
        let tool = shown.get(active).map(|c| c.id.clone());

        let mut rows: Vec<AnyElement> = Vec::with_capacity(count + 4);
        for (idx, cmd) in shown.iter().enumerate() {
            if idx == 0 || shown[idx - 1].group != cmd.group {
                rows.push(
                    div()
                        .px(u(8.))
                        .pt(u(10.))
                        .pb(u(4.))
                        .child(ui::label(cmd.group.label()))
                        .into_any_element(),
                );
            }
            let on = idx == active;
            let action = cmd.action;
            rows.push(
                div()
                    .id(("palette-item", idx))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(8.))
                    .h(u(34.))
                    .px(u(8.))
                    .rounded(u(5.))
                    .cursor_pointer()
                    .map(|d| if on { d.bg(theme::bg_selected()) } else { d.hover(|s| s.bg(theme::bg_hover())) })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.selected != idx {
                            this.selected = idx;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PaletteEvent::Run(action))))
                    .child(div().flex().text_color(theme::text_secondary()).child(ui::icon(cmd.icon, 16., theme::text_secondary())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(u(8.))
                            .child(div().flex_none().max_w(relative(0.7)).truncate().child(cmd.title.clone()))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(u(11.))
                                    .text_color(theme::text_tertiary())
                                    .child(cmd.hint.clone()),
                            ),
                    )
                    .when(!cmd.keys.is_empty(), |d| d.child(ui::kbd_group(&cmd.keys)))
                    .into_any_element(),
            );
        }

        div()
            .id("palette")
            .key_context("Palette")
            .occlude()
            .on_action(cx.listener(|this, _: &act::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &act::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &act::Confirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|_, _: &act::Close, _, cx| cx.emit(PaletteEvent::Close)))
            // Un clic dans la palette ne doit pas atteindre le voile, qui la fermerait.
            .on_click(|_, _, cx| cx.stop_propagation())
            .w(u(600.))
            .max_w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(u(12.))
            .bg(theme::bg_raised())
            .border_1()
            .border_color(theme::border_default())
            .shadow_2xl()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .h(u(48.))
                    .pl(u(14.))
                    .pr(u(12.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(div().flex().text_color(theme::text_tertiary()).child(ui::icon(IconName::Search, 16., theme::text_tertiary())))
                    .child(div().flex_1().min_w_0().text_size(u(15.)).child(Input::new(&self.input)))
                    .child(ui::kbd("Échap")),
            )
            .child(
                div()
                    .id("palette-list")
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .max_h(u(360.))
                    .flex()
                    .flex_col()
                    .gap(u(1.))
                    .p(u(6.))
                    .children(rows)
                    .when(count == 0, |d| {
                        d.child(
                            div()
                                .py(u(16.))
                                .px(u(8.))
                                .text_center()
                                .text_size(u(12.))
                                .text_color(theme::text_tertiary())
                                .child(format!("Aucune commande ne correspond à « {} ».", self.query)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(16.))
                    .h(u(34.))
                    .px(u(14.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_panel())
                    .text_size(u(11.))
                    .text_color(theme::text_tertiary())
                    .child(hint(&["↑", "↓"], "parcourir"))
                    .child(hint(&["⏎"], "exécuter"))
                    .child(hint(&["Échap"], "fermer"))
                    .when_some(tool, |d, tool| {
                        d.child(
                            div()
                                .ml_auto()
                                .flex()
                                .items_center()
                                .gap(u(4.))
                                .min_w_0()
                                .child("outil")
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .truncate()
                                        .child(tool),
                                ),
                        )
                    }),
            )
    }
}

fn hint(keys: &[&str], text: &'static str) -> impl IntoElement {
    div().flex().items_center().gap(u(3.)).child(ui::kbd_group(keys)).child(div().ml(u(3.)).child(text))
}
