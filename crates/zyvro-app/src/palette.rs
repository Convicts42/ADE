//! ZPalette : Ctrl K. Les intentions du projet et les commandes, recherche
//! sans accents, flèches, Entrée, Échap.

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, EventEmitter, FontWeight, ScrollHandle, SharedString, Subscription, Window, div};
use zyvro_core::command::{self, Command, Group};
use zyvro_core::ids::{IntentId, TaskId};
use zyvro_core::text::fold;
use zyvro_core::{Action, IconName};

use crate::actions as act;
use crate::theme::{self, Tone, radius, size, sp, text, u};
use crate::ui;

/// Hauteur maximale de la liste ; au-delà, elle défile.
const LIST_MAX_H: f32 = 360.0;
/// Intentions montrées sans recherche (les plus pressantes), puis en cherchant.
const INTENTS_IDLE: usize = 5;
const INTENTS_FOUND: usize = 8;
/// Le retrait de la liste : le liseré de sélection se pose sur le bord de la palette.
const ROW_INSET: f32 = sp::S4;
/// Hauteur du champ de recherche, en tête de palette.
const SEARCH_H: f32 = 52.0;

pub enum PaletteEvent {
    Run(Action),
    OpenIntent(IntentId),
    /// « T-3 » tapé : la revue de cette tâche, dans le fil de son intention.
    OpenTask(IntentId, TaskId),
    Close,
}

/// Une intention que la palette sait ouvrir.
pub struct PaletteIntent {
    pub id: IntentId,
    pub title: String,
    pub note: String,
    pub tone: Option<Tone>,
    /// Ce où l'on cherche, sans accents : son identifiant, son titre, son texte, ses tâches.
    pub hay: String,
    pub tasks: Vec<TaskId>,
}

/// Les groupes de la palette, dans l'ordre d'affichage.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Intents,
    GoTo,
    Actions,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Section::Intents => "Intentions",
            Section::GoTo => "Aller à",
            Section::Actions => "Actions",
        }
    }
}

/// Une ligne : une intention ou une commande (index dans leur liste).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Intent(usize),
    Command(usize),
}

pub struct Palette {
    input: gpui_kit::Entity<InputState>,
    commands: Vec<Command>,
    intents: Vec<PaletteIntent>,
    query: String,
    selected: usize,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(commands: Vec<Command>, intents: Vec<PaletteIntent>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher une intention, une commande…"));
        let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.query = input.read(cx).value().to_string();
                this.selected = 0;
                this.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        Self { input, commands, intents, query: String::new(), selected: 0, scroll: ScrollHandle::new(), _subscription: subscription }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Ce qui répond à la recherche, groupe par groupe.
    fn shown(&self) -> Vec<(Section, Entry)> {
        let words: Vec<String> = fold(&self.query).split_whitespace().map(str::to_owned).collect();
        let limit = if words.is_empty() { INTENTS_IDLE } else { INTENTS_FOUND };
        let mut out: Vec<(Section, Entry)> = self
            .intents
            .iter()
            .enumerate()
            .filter(|(_, i)| words.iter().all(|w| i.hay.contains(w.as_str())))
            .take(limit)
            .map(|(i, _)| (Section::Intents, Entry::Intent(i)))
            .collect();
        let found = command::search(&self.commands, &self.query);
        let matched = |c: &Command| found.iter().any(|f| std::ptr::eq(*f, c));
        for section in [Section::GoTo, Section::Actions] {
            out.extend(
                self.commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| (c.group == Group::Navigation) == (section == Section::GoTo) && matched(c))
                    .map(|(i, _)| (section, Entry::Command(i))),
            );
        }
        out
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let shown = self.shown();
        if shown.is_empty() {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(shown.len() as isize) as usize;
        self.scroll.scroll_to_item(row_index(&shown, self.selected));
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        match self.shown().get(self.selected).map(|(_, e)| *e) {
            Some(Entry::Intent(i)) => {
                let intent = &self.intents[i];
                match self.query.trim().parse::<TaskId>().ok().filter(|t| self.query.contains('-') && intent.tasks.contains(t)) {
                    Some(task) => cx.emit(PaletteEvent::OpenTask(intent.id, task)),
                    None => cx.emit(PaletteEvent::OpenIntent(intent.id)),
                }
            }
            Some(Entry::Command(i)) => cx.emit(PaletteEvent::Run(self.commands[i].action)),
            None => {}
        }
    }

    fn row(&self, idx: usize, entry: Entry, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = ("palette-item", idx);
        let hover = cx.listener(move |this: &mut Self, _: &gpui_kit::MouseMoveEvent, _, cx| {
            if this.selected != idx {
                this.selected = idx;
                cx.notify();
            }
        });
        match entry {
            Entry::Intent(i) => {
                let intent = &self.intents[i];
                let target = intent.id;
                let lead = match intent.tone {
                    Some(Tone::Success) => ui::icon(IconName::Check, 14., Tone::Success.solid()).into_any_element(),
                    tone => div().flex().items_center().justify_center().size(u(16.)).child(ui::dot(tone, false)).into_any_element(),
                };
                palette_row(id, on)
                    .on_mouse_move(hover)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PaletteEvent::OpenIntent(target))))
                    .child(lead)
                    .child(title(intent.title.clone(), on))
                    .child(secondary(intent.note.clone()))
                    .into_any_element()
            }
            Entry::Command(i) => {
                let cmd = &self.commands[i];
                let action = cmd.action;
                palette_row(id, on)
                    .on_mouse_move(hover)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PaletteEvent::Run(action))))
                    .child(ui::icon(cmd.icon, 16., if on { Tone::Accent.text() } else { theme::text_tertiary() }))
                    .child(title(cmd.title.clone(), on))
                    .child(secondary(ui::capitalize(&cmd.hint)))
                    .when(!cmd.keys.is_empty(), |d| d.child(ui::kbd(cmd.keys.join(" "))))
                    .into_any_element()
            }
        }
    }
}

/// Une ligne de la palette : la sélection (clavier ou pointeur) prend le fond
/// bleu discret (`--bg-selected`).
fn palette_row(id: impl Into<gpui_kit::ElementId>, on: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW))
        .px(u(sp::S5))
        .rounded(u(radius::MD))
        .cursor_pointer()
        .text_size(u(text::CONTROL))
        .when(on, |d| d.bg(theme::bg_selected()))
        .active(|s| s.bg(theme::bg_active()))
}

/// Le titre d'une ligne : il prend la place, se coupe s'il le faut.
fn title(t: impl Into<SharedString>, on: bool) -> impl IntoElement {
    div()
        .flex_shrink(1.)
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on { theme::text_primary() } else { theme::text_secondary() })
        .child(t.into())
}

/// Index de la ligne dans la liste, en-têtes de groupe compris.
fn row_index(shown: &[(Section, Entry)], item: usize) -> usize {
    let mut row = 0;
    for (i, (section, _)) in shown.iter().enumerate() {
        if i == 0 || shown[i - 1].0 != *section {
            row += 1;
        }
        if i == item {
            return row;
        }
        row += 1;
    }
    row
}

/// Le détail d'une ligne, à droite du titre, discret.
fn secondary(t: impl Into<SharedString>) -> impl IntoElement {
    div().flex_1().min_w_0().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(t.into())
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown();
        let count = shown.len();
        let active = self.selected.min(count.saturating_sub(1));

        let mut rows: Vec<AnyElement> = Vec::with_capacity(count + 3);
        let mut height = 2. * ROW_INSET;
        for (idx, (section, entry)) in shown.iter().enumerate() {
            if idx == 0 || shown[idx - 1].0 != *section {
                rows.push(
                    div()
                        .flex()
                        .flex_none()
                        .items_end()
                        .h(u(size::ROW_COMPACT))
                        .px(u(sp::S5))
                        .pb(u(sp::S3))
                        .child(ui::label(section.label()))
                        .into_any_element(),
                );
                height += size::ROW_COMPACT;
            }
            rows.push(self.row(idx, *entry, idx == active, cx));
            height += size::ROW;
        }
        let list_h = if count == 0 { size::ROW_TALL * 2. } else { height.min(LIST_MAX_H) };

        // Le pied dit ce que fait Entrée, et le raccourci direct de la commande choisie.
        let (verb, keys): (&str, Vec<&'static str>) = match shown.get(active).map(|(_, e)| *e) {
            Some(Entry::Intent(_)) => ("ouvrir le fil", Vec::new()),
            Some(Entry::Command(i)) => ("exécuter", self.commands[i].keys.clone()),
            None => ("exécuter", Vec::new()),
        };

        ui::fade_in(
            "palette-fade",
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
                .w(u(620.))
                .max_w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(theme::bg_raised())
                .rounded(u(radius::XL))
                .shadow(theme::shadow(3))
                // Le champ, posé sur un ton plus clair que la liste.
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S5))
                        .h(u(SEARCH_H))
                        .pl(u(sp::S7 + 2.))
                        .pr(u(sp::S6))
                        .bg(theme::bg_hover())
                        .child(ui::icon(IconName::Search, 18., theme::text_tertiary()))
                        .child(div().flex_1().min_w_0().text_size(u(text::MD)).child(Input::new(&self.input)))
                        .child(ui::kbd("Échap")),
                )
                .child(
                    div().flex().flex_col().h(u(list_h)).child(ui::scroll_y(
                        "palette-scrollbar",
                        &self.scroll,
                        div()
                            .id("palette-list")
                            .flex()
                            .flex_col()
                            .p(u(ROW_INSET))
                            .children(rows)
                            .when(count == 0, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .gap(u(sp::S4))
                                        .text_size(u(text::SM))
                                        .text_color(theme::text_tertiary())
                                        .child(ui::icon(IconName::Search, 14., theme::text_disabled()))
                                        .child(format!("Rien ne correspond à « {} ».", self.query.trim())),
                                )
                            }),
                    )),
                )
                // Le pied, en creux : ce que font les touches.
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S7))
                        .h(u(size::CONTROL_LG))
                        .px(u(sp::S7))
                        .bg(theme::bg_panel())
                        .child(ui::key_hint(&["↑", "↓"], "parcourir"))
                        .child(ui::key_hint(&["Entrée"], verb))
                        .child(ui::key_hint(&["Échap"], "fermer"))
                        .when(!keys.is_empty(), |d| {
                            d.child(
                                div()
                                    .ml_auto()
                                    .flex()
                                    .items_center()
                                    .gap(u(sp::S3))
                                    .text_size(u(text::XS))
                                    .text_color(theme::text_tertiary())
                                    .child("Raccourci")
                                    .child(ui::kbd_group(&keys)),
                            )
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_en_tetes_de_groupe_comptent_dans_le_defilement() {
        let shown = [
            (Section::Intents, Entry::Intent(0)),
            (Section::Intents, Entry::Intent(1)),
            (Section::GoTo, Entry::Command(0)),
            (Section::Actions, Entry::Command(1)),
        ];
        // En-tête, intention, intention, en-tête, commande, en-tête, commande.
        assert_eq!(row_index(&shown, 0), 1);
        assert_eq!(row_index(&shown, 1), 2);
        assert_eq!(row_index(&shown, 2), 4);
        assert_eq!(row_index(&shown, 3), 6);
    }
}
