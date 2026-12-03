//! Les shells d'Atlas Editor : de vrais terminaux (PowerShell, ou le shell du
//! système) ouverts dans le dossier du projet ou dans l'emplacement de travail
//! d'une tâche, en bas de la fenêtre.
//!
//! L'émulation (séquences VT, grille, défilement, sélection, ConPTY sous
//! Windows) vient d'`alacritty_terminal`, celle de Zed ; Atlas Editor la dessine avec
//! GPUI, ligne par ligne, aux couleurs du ZDS. Chaque shell tient son
//! fil de lecture et un historique borné : la mémoire reste petite.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb as AnsiRgb};
use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle, FontStyle, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba, ScrollDelta, ScrollEvent,
    SharedString, StrikethroughStyle, StyledText, Task, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, font, point,
    px, size,
};
use zyvro_core::IconName;

use crate::theme::{self, REM_PX, Tone, sp, text, u};
use crate::ui;

/// Le contexte clavier d'un shell : les raccourcis d'Atlas Editor s'y taisent.
pub const CONTEXT: &str = "Terminal";
/// La taille du texte, en px à 100 % (suit le zoom).
const FONT_PX: f32 = 13.0;
/// L'interligne, en multiple de la taille du texte.
const LINE: f32 = 1.4;
/// Lignes gardées au-dessus de l'écran, par shell : assez pour relire une
/// compilation, borné pour la mémoire (une ligne de 200 colonnes ≈ 5 Ko).
const HISTORY: usize = 3000;

/// Ce que le fil de lecture d'un shell signale à l'interface.
#[derive(Clone)]
struct Listener {
    id: u64,
    events: async_channel::Sender<(u64, TermEvent)>,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.events.try_send((self.id, event));
    }
}

/// La taille de la grille, comme `alacritty_terminal` la veut.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GridSize {
    cols: u16,
    rows: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

/// Un shell ouvert.
struct Shell {
    id: u64,
    /// Le projet auquel il appartient (son dossier).
    project: PathBuf,
    /// Ce que dit l'onglet : le projet, ou la tâche (« T-3 »).
    label: String,
    cwd: PathBuf,
    /// Le titre que le programme donne (OSC 0/2), s'il en donne un.
    title: Option<String>,
    term: Arc<FairMutex<Term<Listener>>>,
    pty: EventLoopSender,
    size: GridSize,
    exited: bool,
}

impl Shell {
    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.pty.send(Msg::Input(bytes.into()));
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Le fil de lecture s'arrête et ConPTY ferme le shell avec lui.
        let _ = self.pty.send(Msg::Shutdown);
    }
}

/// Les mesures d'une case de la grille, à la taille courante.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    font_size: Pixels,
    cell_w: Pixels,
    line_h: Pixels,
}

/// Le panneau des shells : ceux de tous les projets ouverts ; on montre ceux
/// du projet affiché.
pub struct Shells {
    pub(crate) focus: FocusHandle,
    list: Vec<Shell>,
    /// Le shell montré, par projet.
    active: HashMap<PathBuf, u64>,
    /// Le projet affiché.
    project: PathBuf,
    next_id: u64,
    events: async_channel::Sender<(u64, TermEvent)>,
    /// Où la grille a été peinte la dernière fois (coordonnées de la fenêtre).
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    metrics: Option<Metrics>,
    /// Une sélection à la souris est en cours.
    selecting: bool,
    /// Le dernier échec de lancement, montré à la place de la grille.
    error: Option<String>,
    _pump: Task<()>,
}

impl Shells {
    pub fn new(project: PathBuf, cx: &mut Context<Self>) -> Self {
        let (events, rx) = async_channel::unbounded::<(u64, TermEvent)>();
        // Les nouvelles des fils de lecture, sur le fil de l'interface.
        let pump = cx.spawn(async move |this, cx| {
            while let Ok((id, event)) = rx.recv().await {
                if this.update(cx, |shells, cx| shells.on_event(id, event, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            focus: cx.focus_handle(),
            list: Vec::new(),
            active: HashMap::new(),
            project,
            next_id: 1,
            events,
            bounds: Rc::new(Cell::new(None)),
            metrics: None,
            selecting: false,
            error: None,
            _pump: pump,
        }
    }

    /// Le projet affiché change : ses shells à lui.
    pub fn show_project(&mut self, project: &Path) {
        if self.project != project {
            self.project = project.to_path_buf();
            self.selecting = false;
            self.error = None;
        }
    }

    /// Un projet fermé : ses shells s'arrêtent.
    pub fn forget_project(&mut self, project: &Path, cx: &mut Context<Self>) {
        self.list.retain(|s| s.project != project);
        self.active.remove(project);
        cx.notify();
    }

    /// Le projet affiché a des shells.
    pub fn has_shells(&self) -> bool {
        self.list.iter().any(|s| s.project == self.project)
    }

    /// Le panneau a quelque chose à montrer au projet affiché : un shell, ou
    /// l'échec du dernier lancement.
    pub fn has_content(&self) -> bool {
        self.has_shells() || self.error.is_some()
    }

    /// Les shells, tous projets confondus (pour la barre d'état).
    pub fn count(&self) -> usize {
        self.list.len()
    }

    fn shown(&self) -> Option<&Shell> {
        let id = self.active.get(&self.project).copied();
        self.list.iter().find(|s| s.project == self.project && Some(s.id) == id).or_else(|| self.list.iter().find(|s| s.project == self.project))
    }

    fn shown_mut(&mut self) -> Option<&mut Shell> {
        let id = self.shown()?.id;
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// Ouvre un shell dans `cwd`, pour le projet affiché, et le montre.
    pub fn open(&mut self, cwd: PathBuf, label: String, window: &mut Window, cx: &mut Context<Self>) {
        let size = self.metrics.and_then(|m| self.bounds.get().map(|b| grid_size(b, m))).unwrap_or(GridSize { cols: 100, rows: 24 });
        let (cell_w, line_h) = self.metrics.map_or((8, 18), |m| (f32::from(m.cell_w) as u16, f32::from(m.line_h) as u16));
        match spawn(self.next_id, &cwd, size, cell_w, line_h, self.events.clone()) {
            Ok((term, pty)) => {
                let id = self.next_id;
                self.next_id += 1;
                self.list.push(Shell { id, project: self.project.clone(), label, cwd, title: None, term, pty, size, exited: false });
                self.active.insert(self.project.clone(), id);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Un shell dans le dossier du projet, s'il n'y en a encore aucun.
    pub fn ensure_one(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_shells() {
            let cwd = self.project.clone();
            self.open(cwd, label.to_owned(), window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Le shell terminé repart, dans le même dossier et sous le même nom, à sa place.
    fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.shown().filter(|s| s.exited).map(|s| (s.id, s.cwd.clone(), s.label.clone())) else { return };
        let (id, cwd, label) = old;
        let at = self.list.iter().position(|s| s.id == id);
        self.list.retain(|s| s.id != id);
        self.open(cwd, label, window, cx);
        // Le nouveau reprend la place de l'ancien parmi les onglets.
        if let Some(at) = at
            && let Some(new) = self.list.pop()
        {
            self.list.insert(at.min(self.list.len()), new);
        }
    }

    fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        self.list.retain(|s| s.id != id);
        if self.active.get(&self.project) == Some(&id) {
            self.active.remove(&self.project);
        }
        if !self.has_content() {
            cx.emit(ShellsEmptied);
        }
        cx.notify();
    }

    fn on_event(&mut self, id: u64, event: TermEvent, cx: &mut Context<Self>) {
        let Some(shell) = self.list.iter_mut().find(|s| s.id == id) else { return };
        match event {
            TermEvent::Wakeup | TermEvent::CursorBlinkingChange | TermEvent::MouseCursorDirty => {}
            TermEvent::Title(title) => shell.title = Some(title).filter(|t| !t.trim().is_empty()),
            TermEvent::ResetTitle => shell.title = None,
            TermEvent::PtyWrite(text) => shell.write(text.into_bytes()),
            TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            TermEvent::ClipboardLoad(_, format) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                shell.write(format(&text).into_bytes());
            }
            TermEvent::ColorRequest(index, format) => {
                let rgb = shell.term.lock().colors()[index].unwrap_or_else(|| palette_rgb(index));
                shell.write(format(rgb).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(format) => {
                let m = self.metrics.unwrap_or(Metrics { font_size: px(13.), cell_w: px(8.), line_h: px(18.) });
                let size = window_size(shell.size, m);
                shell.write(format(size).into_bytes());
            }
            TermEvent::Bell => {}
            TermEvent::Exit | TermEvent::ChildExit(_) => shell.exited = true,
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Clavier, presse-papiers
    // -----------------------------------------------------------------------

    /// Ce que l'utilisateur tape part au shell, et la vue revient en bas.
    fn input(&mut self, bytes: Vec<u8>) {
        let Some(shell) = self.shown_mut() else { return };
        if shell.exited {
            return;
        }
        {
            let mut term = shell.term.lock();
            term.selection = None;
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
            }
        }
        shell.write(bytes);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();
        // Sur Mac, ⌘ n'est jamais pour le shell : ⌘C et ⌘V copient et collent
        // (comme dans Terminal), les autres sont les raccourcis d'Atlas Editor.
        if cfg!(target_os = "macos") && m.platform {
            match key {
                "c" => self.copy(cx),
                "v" => self.paste(cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        // Toutes les autres touches sont au shell : le reste de la fenêtre n'en voit aucune.
        cx.stop_propagation();
        // Copier, coller : comme dans Windows Terminal (sur Mac, Ctrl+C et Ctrl+V restent au shell).
        let windows_keys = !cfg!(target_os = "macos");
        if windows_keys && m.control && !m.alt && (key == "c" && m.shift || key == "c" && self.has_selection()) {
            self.copy(cx);
            return;
        }
        if windows_keys && (m.control && !m.alt && key == "v" || m.shift && key == "insert") {
            self.paste(cx);
            return;
        }
        if m.shift && !m.control && matches!(key, "pageup" | "pagedown") {
            let rows = self.shown().map_or(10, |s| s.size.rows as i32 - 1);
            self.scroll(if key == "pageup" { rows } else { -rows }, cx);
            return;
        }
        let mode = self.shown().map(|s| *s.term.lock().mode()).unwrap_or(TermMode::NONE);
        if let Some(bytes) = key_bytes(ks, mode) {
            self.input(bytes);
            cx.notify();
        }
        // Les caractères (accents et touches mortes compris) arrivent par
        // le gestionnaire de saisie : voir `replace_text_in_range`.
        let _ = window;
    }

    fn has_selection(&self) -> bool {
        self.shown().is_some_and(|s| s.term.lock().selection.as_ref().is_some_and(|sel| !sel.is_empty()))
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shown() else { return };
        let text = {
            let mut term = shell.term.lock();
            let text = term.selection_to_string();
            term.selection = None;
            text
        };
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let bracketed = self.shown().is_some_and(|s| s.term.lock().mode().contains(TermMode::BRACKETED_PASTE));
        self.input(paste_bytes(&text, bracketed));
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Souris : sélection, défilement
    // -----------------------------------------------------------------------

    fn grid_point(&self, position: gpui_kit::Point<Pixels>) -> Option<(GridPoint, Side)> {
        let (bounds, m, shell) = (self.bounds.get()?, self.metrics?, self.shown()?);
        let x = f32::from(position.x - bounds.origin.x).max(0.);
        let y = f32::from(position.y - bounds.origin.y).max(0.);
        let cell = x / f32::from(m.cell_w);
        let col = (cell as usize).min(shell.size.cols.saturating_sub(1) as usize);
        let row = ((y / f32::from(m.line_h)) as usize).min(shell.size.rows.saturating_sub(1) as usize);
        let offset = shell.term.lock().grid().display_offset() as i32;
        let side = if cell.fract() > 0.5 { Side::Right } else { Side::Left };
        Some((GridPoint::new(Line(row as i32 - offset), Column(col)), side))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((at, side)) = self.grid_point(event.position) else { return };
        let Some(shell) = self.shown() else { return };
        let mut term = shell.term.lock();
        match (&mut term.selection, event.modifiers.shift) {
            (Some(sel), true) => sel.update(at, side),
            _ => {
                let ty = match event.click_count {
                    2 => SelectionType::Semantic,
                    n if n >= 3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                term.selection = Some(Selection::new(ty, at, side));
            }
        }
        drop(term);
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((at, side)) = self.grid_point(event.position) else { return };
        if let Some(shell) = self.shown()
            && let Some(sel) = shell.term.lock().selection.as_mut()
        {
            sel.update(at, side);
        }
        cx.notify();
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        self.selecting = false;
        // Un simple clic ne laisse pas de sélection vide.
        if let Some(shell) = self.shown() {
            let mut term = shell.term.lock();
            if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
                term.selection = None;
            }
        }
        cx.notify();
    }

    fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(m) = self.metrics else { return };
        let lines = match event.delta {
            ScrollDelta::Lines(d) => (d.y * 3.).round() as i32,
            ScrollDelta::Pixels(d) => (f32::from(d.y) / f32::from(m.line_h)).round() as i32,
        };
        if lines == 0 {
            return;
        }
        let mode = self.shown().map(|s| *s.term.lock().mode()).unwrap_or(TermMode::NONE);
        // Dans un programme plein écran (less, vim), la molette fait défiler le programme.
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let seq: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            if let Some(shell) = self.shown() {
                shell.write(seq.repeat(lines.unsigned_abs() as usize));
            }
            return;
        }
        self.scroll(lines, cx);
    }

    fn scroll(&mut self, lines: i32, cx: &mut Context<Self>) {
        if let Some(shell) = self.shown() {
            shell.term.lock().scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Rendu
    // -----------------------------------------------------------------------

    fn measure(&mut self, window: &mut Window) -> Metrics {
        let font_size = window.rem_size() * (FONT_PX / REM_PX);
        if let Some(m) = self.metrics.filter(|m| m.font_size == font_size) {
            return m;
        }
        let text_system = window.text_system();
        let id = text_system.resolve_font(&mono());
        let cell_w = text_system.advance(id, font_size, 'm').map(|a| a.width).unwrap_or(font_size * 0.6);
        let m = Metrics { font_size, cell_w, line_h: (font_size * LINE).round() };
        self.metrics = Some(m);
        m
    }

    /// La grille suit la place que le panneau lui donne.
    fn fit(&mut self, m: Metrics) {
        let Some(bounds) = self.bounds.get() else { return };
        let wanted = grid_size(bounds, m);
        let Some(shell) = self.shown_mut() else { return };
        if shell.size != wanted {
            shell.size = wanted;
            shell.term.lock().resize(wanted);
            let _ = shell.pty.send(Msg::Resize(window_size(wanted, m)));
        }
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown().map(|s| s.id);
        let tabs: Vec<_> = self
            .list
            .iter()
            .filter(|s| s.project == self.project)
            .map(|s| {
                let id = s.id;
                let selected = shown == Some(id);
                let name = match &s.title {
                    Some(t) => format!("{} · {}", s.label, short_title(t)),
                    None => s.label.clone(),
                };
                div()
                    .id(SharedString::from(format!("shell-tab-{id}")))
                    .flex()
                    .items_center()
                    .gap(u(sp::S3))
                    .h_full()
                    .px(u(sp::S5))
                    .border_r_1()
                    .border_color(theme::hairline())
                    .cursor_pointer()
                    .text_size(u(text::XS))
                    .text_color(if selected { theme::text_primary() } else { theme::text_tertiary() })
                    .when(selected, |d| d.bg(theme::bg_inset()))
                    .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover())))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let project = this.project.clone();
                        this.active.insert(project, id);
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(ui::icon(IconName::Terminal, 12., if s.exited { theme::text_disabled() } else { Tone::Accent.text() }))
                    .child(div().max_w(u(220.)).truncate().child(name))
                    .when(s.exited, |d| d.child(div().text_color(theme::text_disabled()).child("terminé")))
                    .child(
                        div()
                            .id(SharedString::from(format!("shell-close-{id}")))
                            .flex()
                            .items_center()
                            .rounded(u(3.))
                            .hover(|s| s.bg(theme::bg_active()))
                            .tooltip(ui::tooltip("Fermer ce shell"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close(id, cx);
                            }))
                            .child(ui::icon(IconName::Close, 11., theme::text_tertiary())),
                    )
            })
            .collect();
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(u(30.))
            .bg(theme::bg_panel())
            .border_b_1()
            .border_color(theme::hairline())
            .children(tabs)
            .child(
                div()
                    .id("shell-new")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h_full()
                    .px(u(sp::S5))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .tooltip(ui::tooltip("Nouveau shell dans le dossier du projet"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let cwd = this.project.clone();
                        let label = project_label(&cwd);
                        this.open(cwd, label, window, cx);
                    }))
                    .child(ui::icon(IconName::Plus, 13., theme::text_tertiary())),
            )
            .child(div().flex_1())
            .children(self.shown().map(|s| {
                div()
                    .px(u(sp::S5))
                    .max_w(u(420.))
                    .truncate()
                    .font_family(theme::font_mono())
                    .text_size(u(text::XS))
                    .text_color(theme::text_disabled())
                    .child(tail_path(&s.cwd))
            }))
    }

    fn render_grid(&mut self, m: Metrics, focused: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity();
        let bounds_cell = self.bounds.clone();
        let focus = self.focus.clone();
        // Mesure la place donnée, et reçoit le texte tapé (accents, touches mortes, IME).
        let probe = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let changed = bounds_cell.get().is_none_or(|b| b.size != bounds.size);
                bounds_cell.set(Some(bounds));
                if changed {
                    window.refresh();
                }
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
            },
        )
        .absolute()
        .size_full();

        let Some(shell) = self.shown() else {
            return div().size_full().child(probe).into_any_element();
        };
        let term = shell.term.lock();
        let content = term.renderable_content();
        let colors = content.colors;
        let offset = content.display_offset as i32;
        let rows = shell.size.rows as usize;
        let selection = content.selection;
        let cursor = content.cursor;
        let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR) && cursor.shape != CursorShape::Hidden;

        let mut lines: Vec<(String, Vec<TextRun>)> = vec![(String::new(), Vec::new()); rows];
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + offset;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = resolve(cell.fg, colors, true);
            let mut bg = resolve(cell.bg, colors, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            let selected = selection.is_some_and(|s| s.contains(indexed.point));
            let at_cursor = show_cursor && focused && cursor.shape == CursorShape::Block && indexed.point == cursor.point;
            let background = if at_cursor {
                fg = Hsla::from(rgb_hex(0x141210));
                Some(Hsla::from(theme::focus_ring()))
            } else if selected {
                Some(Hsla::from(theme::accent_wash()).opacity(2.4))
            } else if bg != default_bg() {
                Some(bg)
            } else {
                None
            };
            let (line, runs) = &mut lines[row as usize];
            let start = line.len();
            line.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(extra) = cell.zerowidth() {
                line.extend(extra.iter());
            }
            let len = line.len() - start;
            let mut f = mono();
            if cell.flags.contains(Flags::BOLD) {
                f.weight = FontWeight::BOLD;
            }
            if cell.flags.contains(Flags::ITALIC) {
                f.style = FontStyle::Italic;
            }
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: cell.flags.contains(Flags::UNDERCURL) });
            let strike = cell.flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) });
            match runs.last_mut() {
                Some(last) if last.font == f && last.color == fg && last.background_color == background && last.underline == underline && last.strikethrough == strike => {
                    last.len += len;
                }
                _ => runs.push(TextRun { len, font: f, color: fg, background_color: background, underline, strikethrough: strike }),
            }
        }

        // Le curseur qui n'est pas un bloc plein : barre, soulignement, bloc creux.
        let cursor_row = cursor.point.line.0 + offset;
        let caret = (show_cursor && cursor_row >= 0 && (cursor_row as usize) < rows && !(focused && cursor.shape == CursorShape::Block)).then(|| {
            let x = m.cell_w * cursor.point.column.0 as f32;
            let y = m.line_h * cursor_row as f32;
            let base = div().absolute().left(x).top(y);
            match (focused, cursor.shape) {
                (true, CursorShape::Beam) => base.w(px(2.)).h(m.line_h).bg(theme::focus_ring()),
                (true, CursorShape::Underline) => base.top(y + m.line_h - px(2.)).w(m.cell_w).h(px(2.)).bg(theme::focus_ring()),
                _ => base.w(m.cell_w).h(m.line_h).border_1().border_color(theme::focus_ring()),
            }
        });
        drop(term);

        // Remonté dans l'historique : un repère pour revenir en bas.
        let back = (offset > 0).then(|| {
            div()
                .id("shell-bottom")
                .absolute()
                .right(u(sp::S5))
                .bottom(u(sp::S3))
                .flex()
                .items_center()
                .gap(u(sp::S2))
                .px(u(sp::S4))
                .py(u(sp::S1))
                .rounded(u(theme::radius::SM))
                .bg(theme::bg_raised())
                .border_1()
                .border_color(theme::border_default())
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .font_family(theme::FONT_SANS)
                .text_size(u(text::XS))
                .text_color(theme::text_secondary())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(shell) = this.shown() {
                        shell.term.lock().scroll_display(Scroll::Bottom);
                    }
                    cx.notify();
                }))
                .child(ui::icon(IconName::ChevronDown, 12., theme::text_tertiary()))
                .child(format!("{offset} ligne{} plus bas", if offset > 1 { "s" } else { "" }))
        });

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family(theme::font_mono())
            .text_size(m.font_size)
            .line_height(m.line_h)
            .text_color(default_fg())
            .child(probe)
            .children(lines.into_iter().map(|(line, runs)| {
                let row = div().h(m.line_h).whitespace_nowrap();
                if line.is_empty() { row } else { row.child(StyledText::new(line).with_runs(runs)) }
            }))
            .children(caret)
            .children(back)
            .into_any_element()
    }
}

/// Le dernier shell du projet affiché vient d'être fermé : la fenêtre replie
/// le panneau (elle ne se redessine pas à chaque sortie d'un shell).
pub struct ShellsEmptied;

impl gpui_kit::EventEmitter<ShellsEmptied> for Shells {}

impl Render for Shells {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.measure(window);
        self.fit(m);
        let focused = self.focus.is_focused(window);
        let exited = self.shown().is_some_and(|s| s.exited);
        let body = match &self.error {
            Some(e) if !self.has_shells() => div()
                .p(u(sp::S7))
                .text_size(u(text::SM))
                .text_color(Tone::Danger.text())
                .child(format!("Le shell n’a pas pu démarrer : {e}"))
                .into_any_element(),
            _ => self.render_grid(m, focused, cx),
        };
        div()
            .id("shells")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_inset())
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &crate::actions::ShellCopy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &crate::actions::ShellPaste, _, cx| this.paste(cx)))
            .child(self.render_tabs(cx))
            .child(
                div()
                    .id("shell-grid")
                    .flex_1()
                    .min_h_0()
                    .px(u(sp::S5))
                    .py(u(sp::S3))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            // Clic droit : copie la sélection, sinon colle (comme la console Windows).
                            window.focus(&this.focus, cx);
                            if this.has_selection() { this.copy(cx) } else { this.paste(cx) }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, e, _, cx| this.mouse_move(e, cx)))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, e, _, cx| this.mouse_up(e, cx)))
                    .on_scroll(cx.listener(|this, e, _, cx| this.scroll_wheel(e, cx)))
                    .child(body),
            )
            .when(exited, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(u(sp::S5))
                        .py(u(sp::S2))
                        .text_size(u(text::XS))
                        .text_color(theme::text_tertiary())
                        .border_t_1()
                        .border_color(theme::hairline())
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .child("Le shell s’est terminé.")
                        .child(ui::button("shell-restart", "Relancer ici", ui::ButtonKind::Secondary, None, true).on_click(cx.listener(|this, _, w, cx| this.restart(w, cx)))),
                )
            })
    }
}

impl EntityInputHandler for Shells {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if !text.is_empty() {
            self.input(text.as_bytes().to_vec());
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, _: &str, _: Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) {
        // La composition en cours (IME) n'est pas montrée : le texte final arrive par `replace_text_in_range`.
    }

    fn bounds_for_range(&mut self, _: Range<usize>, element: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // La fenêtre de composition s'ouvre au curseur.
        let (m, shell) = (self.metrics?, self.shown()?);
        let term = shell.term.lock();
        let cursor = term.grid().cursor.point;
        let row = cursor.line.0 + term.grid().display_offset() as i32;
        let origin = element.origin + point(m.cell_w * cursor.column.0 as f32, m.line_h * row.max(0) as f32);
        Some(Bounds::new(origin, size(m.cell_w, m.line_h)))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ---------------------------------------------------------------------------
// Lancement
// ---------------------------------------------------------------------------

type Spawned = (Arc<FairMutex<Term<Listener>>>, EventLoopSender);

fn spawn(id: u64, cwd: &Path, size: GridSize, cell_w: u16, cell_h: u16, events: async_channel::Sender<(u64, TermEvent)>) -> Result<Spawned, String> {
    let (program, args) = shell_program();
    let mut env = HashMap::new();
    env.insert("TERM".to_owned(), "xterm-256color".to_owned());
    env.insert("COLORTERM".to_owned(), "truecolor".to_owned());
    env.insert("TERM_PROGRAM".to_owned(), "AtlasEditor".to_owned());
    let options = tty::Options {
        shell: Some(tty::Shell::new(program, args)),
        working_directory: Some(cwd.to_path_buf()),
        drain_on_exit: true,
        env,
        #[cfg(windows)]
        escape_args: true,
    };
    let listener = Listener { id, events };
    let config = Config { scrolling_history: HISTORY, ..Config::default() };
    let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
    let ws = WindowSize { num_lines: size.rows, num_cols: size.cols, cell_width: cell_w, cell_height: cell_h };
    let pty = tty::new(&options, ws, id).map_err(|e| e.to_string())?;
    // Le shell meurt avec Atlas Editor, même fermé brutalement (comme les agents).
    #[cfg(windows)]
    zyvro_engine::job::adopt_handle(pty.child_watcher().raw_handle() as _);
    let event_loop = EventLoop::new(term.clone(), listener, pty, options.drain_on_exit, false).map_err(|e| e.to_string())?;
    let sender = event_loop.channel();
    let _ = event_loop.spawn();
    Ok((term, sender))
}

/// Le shell lancé : PowerShell 7 s'il est installé, sinon Windows PowerShell ;
/// ailleurs, `$SHELL`.
fn shell_program() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        let pwsh = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).map(|d| d.join("pwsh.exe")).find(|f| f.is_file()))
            .unwrap_or_default();
        let program = pwsh.map_or_else(|| "powershell.exe".to_owned(), |p| p.display().to_string());
        (program, vec!["-NoLogo".to_owned()])
    }
    #[cfg(not(windows))]
    {
        // Un shell de connexion, comme Terminal sur Mac : .zprofile et .zshrc sont lus.
        (std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned()), vec!["-l".to_owned()])
    }
}

/// Le nom court d'un dossier de projet, pour un onglet.
pub fn project_label(root: &Path) -> String {
    root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// La police de la grille, sans ligatures : « -> » ou « -- » restent deux cases.
fn mono() -> gpui_kit::Font {
    let mut f = font(theme::font_mono());
    f.features = gpui_kit::FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 0)]));
    f
}

/// La fin d'un chemin, qui dit où l'on est (« …\worktrees\slot-2 »).
fn tail_path(path: &Path) -> String {
    let parts: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if parts.len() <= 3 {
        return path.display().to_string();
    }
    let sep = std::path::MAIN_SEPARATOR;
    format!("…{sep}{}", parts[parts.len() - 3..].join(&sep.to_string()))
}

fn short_title(title: &str) -> String {
    // PowerShell met le chemin complet de son exécutable : le nom suffit.
    let t = title.trim();
    let name = t.rsplit(['\\', '/']).next().unwrap_or(t);
    if name.chars().count() > 40 { name.chars().take(40).collect::<String>() + "…" } else { name.to_owned() }
}

fn grid_size(bounds: Bounds<Pixels>, m: Metrics) -> GridSize {
    let cols = (f32::from(bounds.size.width) / f32::from(m.cell_w)).floor().clamp(2., 1000.) as u16;
    let rows = (f32::from(bounds.size.height) / f32::from(m.line_h)).floor().clamp(1., 500.) as u16;
    GridSize { cols, rows }
}

fn window_size(size: GridSize, m: Metrics) -> WindowSize {
    WindowSize { num_lines: size.rows, num_cols: size.cols, cell_width: f32::from(m.cell_w) as u16, cell_height: f32::from(m.line_h) as u16 }
}

// ---------------------------------------------------------------------------
// Touches → octets (xterm)
// ---------------------------------------------------------------------------

/// Les octets d'une touche qui n'est pas un simple caractère : touches
/// nommées, Ctrl+lettre, Alt+caractère. `None` : rien à envoyer d'ici (les
/// caractères passent par le gestionnaire de saisie, AltGr compris).
pub(crate) fn key_bytes(ks: &gpui_kit::Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = ks.modifiers;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    // Le paramètre de modificateurs d'xterm : 1 + Maj 1 + Alt 2 + Ctrl 4.
    let param = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let csi = |letter: char| -> Vec<u8> {
        if param > 1 {
            format!("\x1b[1;{param}{letter}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> { if param > 1 { format!("\x1b[{n};{param}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() } };
    let ss3 = |letter: char| -> Vec<u8> { if param > 1 { format!("\x1b[1;{param}{letter}").into_bytes() } else { format!("\x1bO{letter}").into_bytes() } };
    let alt = |bytes: &[u8]| -> Vec<u8> { if m.alt { [b"\x1b".as_slice(), bytes].concat() } else { bytes.to_vec() } };
    let bytes = match ks.key.as_str() {
        "enter" => alt(b"\r"),
        "backspace" if m.control => alt(b"\x08"),
        "backspace" => alt(b"\x7f"),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => alt(b"\t"),
        "escape" => alt(b"\x1b"),
        "space" if m.control => b"\0".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => ss3('P'),
        "f2" => ss3('Q'),
        "f3" => ss3('R'),
        "f4" => ss3('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        key => {
            // AltGr (Ctrl+Alt sous Windows) compose un caractère : il arrive par la saisie.
            if m.control && m.alt && ks.key_char.is_some() {
                return None;
            }
            // Sur Mac, Option compose ({, [, |, ~ sur un clavier français) : par la saisie aussi.
            if cfg!(target_os = "macos") && m.alt && !m.control && ks.key_char.is_some() {
                return None;
            }
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return None };
            if m.control {
                let code = match c.to_ascii_lowercase() {
                    c @ 'a'..='z' => c as u8 - b'a' + 1,
                    '@' | '2' | ' ' => 0,
                    '[' | '3' => 0x1b,
                    '\\' | '4' => 0x1c,
                    ']' | '5' => 0x1d,
                    '^' | '6' => 0x1e,
                    '_' | '-' | '7' => 0x1f,
                    '?' | '8' => 0x7f,
                    _ => return None,
                };
                alt(&[code])
            } else if m.alt {
                let typed = ks.key_char.clone().unwrap_or_else(|| c.to_string());
                alt(typed.as_bytes())
            } else {
                return None;
            }
        }
    };
    Some(bytes)
}

/// Un collage : fins de ligne en retour chariot ; entre crochets quand le
/// programme le demande (il sait alors que ce n'est pas tapé).
pub(crate) fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        let clean = text.replace('\x1b', "");
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

// ---------------------------------------------------------------------------
// Couleurs : les teintes du ZDS pour les 16 couleurs ANSI
// ---------------------------------------------------------------------------

const ANSI: [u32; 16] = [
    0x242934, 0xF0565E, 0x3DBE7E, 0xF2B23E, 0x4D8DFF, 0xA27CFF, 0x3CC8EA, 0xCDD2DB, //
    0x6B7383, 0xFF8A8F, 0x6AD69E, 0xF6C463, 0x86B4FF, 0xBFA4FF, 0x75DAF2, 0xE8EBF1,
];
const FG: u32 = 0xD5DAE3;
const BG: u32 = 0x0A0B0F;

fn rgb_hex(hex: u32) -> Rgba {
    gpui_kit::rgb(hex)
}

fn default_fg() -> Hsla {
    Hsla::from(rgb_hex(FG))
}

fn default_bg() -> Hsla {
    Hsla::from(rgb_hex(BG))
}

/// La couleur d'un indice de la table (0-255, puis les couleurs nommées).
fn palette_rgb(index: usize) -> AnsiRgb {
    let hex = match index {
        0..=15 => ANSI[index],
        16..=231 => {
            let i = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        232..=255 => {
            let g = 8 + (index as u32 - 232) * 10;
            (g << 16) | (g << 8) | g
        }
        i if i == NamedColor::Background as usize => BG,
        i if i == NamedColor::Cursor as usize => 0x3CC8EA,
        _ => FG,
    };
    AnsiRgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
}

fn to_hsla(rgb: AnsiRgb) -> Hsla {
    Hsla::from(Rgba { r: rgb.r as f32 / 255., g: rgb.g as f32 / 255., b: rgb.b as f32 / 255., a: 1. })
}

fn resolve(color: AnsiColor, colors: &alacritty_terminal::term::color::Colors, fg: bool) -> Hsla {
    let index = match color {
        AnsiColor::Spec(rgb) => return to_hsla(rgb),
        AnsiColor::Indexed(i) => i as usize,
        AnsiColor::Named(named) => {
            // Les couleurs « faibles » et « vives » du premier plan reviennent aux normales.
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                    return colors[NamedColor::Foreground].map_or_else(default_fg, to_hsla);
                }
                NamedColor::Background => return colors[NamedColor::Background].map_or_else(default_bg, to_hsla),
                n if (n as usize) >= NamedColor::DimBlack as usize && (n as usize) <= NamedColor::DimWhite as usize => {
                    n as usize - NamedColor::DimBlack as usize
                }
                n => n as usize,
            }
        }
    };
    let _ = fg;
    colors[index].map_or_else(|| to_hsla(palette_rgb(index)), to_hsla)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Keystroke, Modifiers};

    fn ks(key: &str, modifiers: Modifiers, key_char: Option<&str>) -> Keystroke {
        Keystroke { modifiers, key: key.to_owned(), key_char: key_char.map(str::to_owned) }
    }

    #[test]
    fn named_keys_and_control_letters_become_xterm_bytes() {
        let none = Modifiers::default();
        let ctrl = Modifiers { control: true, ..Modifiers::default() };
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        assert_eq!(key_bytes(&ks("enter", none, None), TermMode::NONE), Some(b"\r".to_vec()));
        assert_eq!(key_bytes(&ks("backspace", none, None), TermMode::NONE), Some(b"\x7f".to_vec()));
        assert_eq!(key_bytes(&ks("up", none, None), TermMode::NONE), Some(b"\x1b[A".to_vec()));
        assert_eq!(key_bytes(&ks("up", none, None), TermMode::APP_CURSOR), Some(b"\x1bOA".to_vec()));
        assert_eq!(key_bytes(&ks("right", ctrl, None), TermMode::NONE), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(key_bytes(&ks("delete", none, None), TermMode::NONE), Some(b"\x1b[3~".to_vec()));
        assert_eq!(key_bytes(&ks("f5", none, None), TermMode::NONE), Some(b"\x1b[15~".to_vec()));
        assert_eq!(key_bytes(&ks("c", ctrl, None), TermMode::NONE), Some(vec![3]));
        assert_eq!(key_bytes(&ks("d", ctrl, None), TermMode::NONE), Some(vec![4]));
        assert_eq!(key_bytes(&ks("b", alt, Some("b")), TermMode::NONE), Some(b"\x1bb".to_vec()));
        // Les caractères passent par la saisie : rien d'ici.
        assert_eq!(key_bytes(&ks("a", none, Some("a")), TermMode::NONE), None);
        let altgr = Modifiers { control: true, alt: true, ..Modifiers::default() };
        assert_eq!(key_bytes(&ks("0", altgr, Some("@")), TermMode::NONE), None, "AltGr compose un caractère");
    }

    #[test]
    fn a_paste_keeps_its_lines_and_brackets_when_asked() {
        assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc".to_vec());
        assert_eq!(paste_bytes("x\x1b[31m", true), b"\x1b[200~x[31m\x1b[201~".to_vec());
    }

    #[test]
    fn the_256_colors_follow_xterm() {
        assert_eq!(palette_rgb(16), AnsiRgb { r: 0, g: 0, b: 0 });
        assert_eq!(palette_rgb(231), AnsiRgb { r: 255, g: 255, b: 255 });
        assert_eq!(palette_rgb(196), AnsiRgb { r: 255, g: 0, b: 0 });
        assert_eq!(palette_rgb(244), AnsiRgb { r: 128, g: 128, b: 128 });
    }
}
