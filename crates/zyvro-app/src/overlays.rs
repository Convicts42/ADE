//! Ce qui passe au-dessus : le menu de l'app (derrière la tuile Z), la cloche
//! (ce qui t'attend, partout), les menus contextuels, les messages éphémères,
//! les confirmations et l'indice de dépôt d'un dossier.
//!
//! Tous suivent le ZDS : surfaces levées (`bg_raised`) cernées d'un trait,
//! ombres 2 (menus, toasts) ou 3 (dialogues), coins doux, petites capitales
//! pour les groupes.

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, ClickEvent, ClipboardItem, Context, Div, ExternalPaths, FontWeight, MouseButton, SharedString, Stateful, Window, anchored, div,
    px, relative,
};
use zyvro_core::command;
use zyvro_core::work::{IntentStatus, Stage};
use zyvro_core::{Action, Actor, Destination, IconName};

use crate::theme::{self, Tone, leading, radius, size, sp, text, u};
use crate::title_bar::TITLE_BAR_H;
use crate::ui::{self, ButtonKind};
use crate::workspace::{MenuTarget, View, Workspace};

/// Commandes du menu de l'app (identifiants du registre), `None` pour un séparateur.
const MENU: &[Option<&str>] = &[
    Some("zyvro_intent_new"),
    Some("zyvro_project_open"),
    Some("zyvro_project_reopen"),
    Some("zyvro_palette"),
    Some("zyvro_decision_next"),
    None,
    Some("zyvro_zoom_in"),
    Some("zyvro_zoom_out"),
    Some("zyvro_zoom_reset"),
    None,
    Some("zyvro_go_settings"),
    Some("zyvro_notifications_toggle"),
    Some("zyvro_shortcuts"),
    None,
    Some("zyvro_quit"),
];

/// Décisions listées sous la cloche, au plus.
const BELL_MAX: usize = 8;
/// Largeur du menu de la cloche.
const BELL_W: f32 = 360.0;
/// Le menu de la cloche s’aligne sur elle : profil et boutons de fenêtre à sa droite.
const BELL_RIGHT: f32 = 3. * 46. + 28. + 10. + 6.;
/// Largeur d'un dialogue de confirmation.
const DIALOG_W: f32 = 440.0;

/// La surface d'un menu flottant : relief, ombre 2, coins doux, pas de bordure.
fn menu_surface() -> Div {
    div().flex().flex_col().p(u(sp::S3)).rounded(u(radius::XL)).bg(theme::bg_raised()).shadow(theme::shadow(2))
}

/// Une entrée de menu : icône, libellé, raccourci à droite ; `danger` pour ce
/// qui détruit. Le clic est à attacher.
fn entry(id: impl Into<gpui_kit::ElementId>, icon: IconName, label: impl Into<SharedString>, keys: &[&str], danger: bool) -> Stateful<Div> {
    let fg = if danger { Tone::Danger.text() } else { theme::text_primary() };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW_COMPACT + sp::S1))
        .px(u(sp::S4))
        .rounded(u(radius::MD))
        .cursor_pointer()
        .text_size(u(text::CONTROL))
        .text_color(fg)
        .whitespace_nowrap()
        .group(ui::HOVER)
        .hover(move |s| s.bg(if danger { Tone::Danger.subtle() } else { theme::bg_hover() }))
        .active(|s| s.bg(theme::bg_active()))
        .child(ui::icon_hover(icon, 15., if danger { Tone::Danger.text() } else { theme::text_tertiary() }, fg))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .when(!keys.is_empty(), |d| d.child(ui::kbd(keys.join(" "))))
}

/// Un séparateur de menu : un espace et un filet à peine marqué.
fn separator() -> Div {
    div().h(u(1.)).mx(u(sp::S4)).my(u(sp::S3)).bg(theme::bg_hover())
}

/// Le voile transparent sous un menu : un clic (gauche ou droit) ailleurs le ferme.
fn backdrop(id: &'static str, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let close = |this: &mut Workspace, _: &gpui_kit::MouseDownEvent, _: &mut Window, cx: &mut Context<Workspace>| {
        this.menu_open = false;
        this.bell_open = false;
        this.context_menu = None;
        cx.notify();
    };
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(close))
        .on_mouse_down(MouseButton::Right, cx.listener(close))
}

impl Workspace {
    pub(crate) fn render_app_menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items: Vec<AnyElement> = MENU
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                None => Some(separator().into_any_element()),
                Some(id) => command::by_id(&self.commands, id).map(|cmd| {
                    let action = cmd.action;
                    let checked = action == Action::ToggleDoNotDisturb && self.dnd;
                    entry(("menu", i), cmd.icon, cmd.title.clone(), &cmd.keys, false)
                        .on_click(cx.listener(move |this, _, w, cx| this.run(action, w, cx)))
                        .when(checked, |d| d.child(ui::icon(IconName::Check, 14., Tone::Accent.text())))
                        .into_any_element()
                }),
            })
            .collect();
        // Les projets fermés récemment : un clic les rouvre.
        let recent: Vec<AnyElement> = self
            .recent_projects()
            .into_iter()
            .take(5)
            .enumerate()
            .map(|(i, root)| {
                let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
                entry(("menu-recent", i), IconName::Folder, name, &[], false)
                    .tooltip(ui::tooltip(root.display().to_string()))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.menu_open = false;
                        this.reopen_recent(Some(root.clone()), w, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let recent = (!recent.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .child(separator())
                .child(div().px(u(sp::S4)).pt(u(sp::S3)).pb(u(sp::S2)).text_size(u(text::XS)).text_color(theme::text_tertiary()).child("Récents"))
                .children(recent)
        });

        div().absolute().inset_0().child(backdrop("menu-backdrop", cx)).child(ui::fade_in(
            "app-menu-fade",
            menu_surface()
                .id("app-menu")
                .occlude()
                .absolute()
                .top(u(TITLE_BAR_H - sp::S2))
                .left(u(sp::S4))
                .w(u(300.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .px(u(sp::S4))
                        .pt(u(sp::S3))
                        .pb(u(sp::S4))
                        .child(ui::display("Atlas Editor", text::LG))
                        .child(div().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(format!("version {}", env!("CARGO_PKG_VERSION")))),
                )
                .children(items)
                .children(recent),
        ))
    }

    /// La cloche : les décisions qui t'attendent, dans tous les projets
    /// ouverts ; un clic t'y emmène. En bas, « Ne pas déranger ».
    pub(crate) fn render_bell_menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let several = self.slots.len() > 1;
        let mut items: Vec<(usize, View, IconName, Tone, String, String)> = Vec::new();
        for index in 0..self.slots.len() {
            let Some(engine) = self.engine_of(index) else { continue };
            let project = self.slots[index].name.clone();
            engine.read(|s| {
                for d in s.open_decisions() {
                    let intent = s.intent_of(d);
                    let place = intent.and_then(|i| s.intents.get(&i)).map_or_else(|| Destination::Atelier.label().to_owned(), |i| i.title());
                    let place = if several { format!("{project} · {place}") } else { place };
                    let (icon, tone) = ui::decision_style(d.kind);
                    let view = intent.map_or(View::Screen(Destination::Atelier), View::Intent);
                    items.push((index, view, icon, tone, d.title.clone(), format!("{} · {place}", d.kind.label())));
                }
            });
        }
        let total = items.len();
        let rows: Vec<AnyElement> = items
            .into_iter()
            .take(BELL_MAX)
            .enumerate()
            .map(|(i, (project, view, icon, tone, title, detail))| {
                div()
                    .id(("bell-item", i))
                    .flex()
                    .items_start()
                    .gap(u(sp::S5))
                    .px(u(sp::S4))
                    .py(u(sp::S4))
                    .rounded(u(radius::MD))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active()))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.bell_open = false;
                        if project != this.active_project {
                            this.switch_project(project, w, cx);
                        }
                        match view {
                            View::Intent(id) => this.select_intent(id, w, cx),
                            other => this.set_view(other, w, cx),
                        }
                    }))
                    .child(ui::tile(icon, 28., 14., Some(tone)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(u(sp::S1))
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(u(text::CONTROL)).font_weight(FontWeight::MEDIUM).child(title))
                            .child(div().truncate().text_size(u(text::XS)).text_color(theme::text_tertiary()).child(detail)),
                    )
                    .into_any_element()
            })
            .collect();
        let dnd = self.dnd;

        div().absolute().inset_0().child(backdrop("bell-backdrop", cx)).child(ui::fade_in(
            "bell-fade",
            menu_surface()
                .id("bell-menu")
                .occlude()
                .absolute()
                .top(u(TITLE_BAR_H - sp::S2))
                .right(u(BELL_RIGHT))
                .w(u(BELL_W))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(u(sp::S4))
                        .pt(u(sp::S3))
                        .pb(u(sp::S3))
                        .child(ui::label("T’attend").text_color(Tone::Attention.solid()))
                        .when(total > 0, |d| d.child(ui::key_hint(&["Ctrl", "J"], "ton tour"))),
                )
                .when(total == 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S4))
                            .px(u(sp::S4))
                            .py(u(sp::S6))
                            .text_size(u(text::SM))
                            .text_color(theme::text_secondary())
                            .child(ui::icon(IconName::Check, 16., Tone::Success.solid()))
                            .child("Rien ne t’attend : les agents avancent seuls."),
                    )
                })
                .children(rows)
                .when(total > BELL_MAX, |d| {
                    d.child(div().px(u(sp::S4)).py(u(sp::S3)).text_size(u(text::XS)).text_color(theme::text_tertiary()).child(format!("Et {} de plus.", total - BELL_MAX)))
                })
                .child(separator())
                .child(
                    entry("bell-dnd", if dnd { IconName::Bell } else { IconName::BellOff }, if dnd { "Réactiver les notifications" } else { "Ne pas déranger" }, &[], false)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.bell_open = false;
                            this.run(Action::ToggleDoNotDisturb, w, cx);
                        }))
                        .when(dnd, |d| d.child(ui::icon(IconName::Check, 14., Tone::Accent.text()))),
                ),
        ))
    }

    /// Le menu d'un clic droit : sur une intention (ouvrir, renommer, copier,
    /// abandonner) ou sur un onglet de projet (fermer, dossier, chemin).
    pub(crate) fn render_context_menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(menu) = self.context_menu.as_ref() else { return div().into_any_element() };
        let (target, at) = (menu.target, menu.at);
        let items: Vec<AnyElement> = match target {
            MenuTarget::Intent(id) => {
                let info = self.engine.read(|s| {
                    s.intents.get(&id).map(|i| {
                        let merged = i.tasks.iter().filter_map(|t| s.tasks.get(t)).any(|t| t.stage == Stage::Merged) || i.tasks.iter().any(|t| !s.tasks.contains_key(t));
                        // La revue qui t'attend dans ce fil, s'il y en a une.
                        let review = s.open_decisions().filter(|d| d.kind == zyvro_core::decision::DecisionKind::Review && s.intent_of(d) == Some(i.id)).find_map(|d| d.task);
                        (i.title(), i.may_rename(&Actor::Human), !i.status.is_closed() && i.status != IntentStatus::Dropped && !merged, review)
                    })
                });
                let Some((title, renamable, droppable, review)) = info else { return div().into_any_element() };
                let mut v = vec![
                    entry("ctx-open", IconName::Message, "Ouvrir le fil", &[], false)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.context_menu = None;
                            this.select_intent(id, w, cx);
                        }))
                        .into_any_element(),
                ];
                if renamable {
                    v.push(
                        entry("ctx-rename", IconName::Edit, "Renommer", &["F2"], false)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.context_menu = None;
                                this.rename_in_sidebar(id, w, cx);
                            }))
                            .into_any_element(),
                    );
                }
                if let Some(task) = review {
                    v.push(
                        entry("ctx-review", IconName::Eye, format!("Ouvrir la revue de {task}"), &[], false)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.context_menu = None;
                                this.select_intent(id, w, cx);
                                this.go_review(task, w, cx);
                            }))
                            .into_any_element(),
                    );
                }
                v.push(
                    entry("ctx-copy-id", IconName::Copy, format!("Copier l’identifiant ({id})"), &[], false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
                            this.notify_success("Identifiant copié", &id.to_string(), cx);
                        }))
                        .into_any_element(),
                );
                v.push(
                    entry("ctx-copy-title", IconName::Copy, "Copier le titre", &[], false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(title.clone()));
                            this.notify_success("Titre copié", &title, cx);
                        }))
                        .into_any_element(),
                );
                if droppable {
                    v.push(separator().into_any_element());
                    v.push(
                        entry("ctx-drop", IconName::Close, "Abandonner…", &[], true)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.context_menu = None;
                                this.confirm_abandon = Some(id);
                                // Échap et Entrée vont au dialogue, pas à un champ.
                                w.focus(&this.focus, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                v
            }
            MenuTarget::Project(index) => {
                let Some(slot) = self.slots.get(index) else { return div().into_any_element() };
                let root = slot.root.clone();
                let path = root.display().to_string();
                let closable = self.slots.len() > 1;
                let mut v = vec![
                    entry("ctx-reveal", IconName::Folder, crate::platform::open_folder_label(), &[], false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            cx.open_with_system(&root);
                            cx.notify();
                        }))
                        .into_any_element(),
                    entry("ctx-copy-path", IconName::Copy, "Copier le chemin", if index == self.active_project { &["Ctrl", "Maj", "C"] } else { &[] }, false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                            this.notify_success("Chemin copié", &path, cx);
                        }))
                        .into_any_element(),
                ];
                if closable {
                    v.push(separator().into_any_element());
                    v.push(
                        entry("ctx-close", IconName::Close, "Fermer le projet", &[], true)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.context_menu = None;
                                this.request_close_project(index, w, cx);
                            }))
                            .into_any_element(),
                    );
                }
                v
            }
        };

        div()
            .absolute()
            .inset_0()
            .child(backdrop("context-backdrop", cx))
            .child(
                anchored().position(at).anchor(Anchor::TopLeft).snap_to_window_with_margin(px(sp::S4)).child(ui::fade_in(
                    "context-fade",
                    menu_surface().id("context-menu").occlude().min_w(u(220.)).mt(u(sp::S1)).children(items),
                )),
            )
            .into_any_element()
    }

    /// Les messages éphémères, empilés en bas à droite (trois au plus, le plus
    /// récent en bas). Un clic en ferme un.
    pub(crate) fn render_toasts(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let toasts: Vec<AnyElement> = self
            .toasts
            .iter()
            .map(|toast| {
                let id = toast.id;
                let tone = toast.tone.tone();
                ui::fade_in(
                    SharedString::from(format!("toast-fade-{id}")),
                    div()
                        .id(SharedString::from(format!("toast-{id}")))
                        .occlude()
                        .relative()
                        .w_full()
                        .flex()
                        .gap(u(sp::S5))
                        .items_start()
                        .py(u(sp::S6))
                        .pl(u(sp::S6))
                        .pr(u(sp::S4))
                        .rounded(u(radius::XL))
                        .overflow_hidden()
                        .bg(theme::bg_raised())
                        .shadow(theme::shadow(2))
                        // Un clic ferme un toast d'information ; une erreur, elle, se ferme par sa croix (on la copie d'abord).
                        .when(toast.tone != crate::workspace::ToastTone::Error, |t| {
                            t.cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active()))
                                .on_click(cx.listener(move |this, _, _, cx| this.close_toast(id, cx)))
                        })
                        // Le ton, en tuile : une teinte, une icône.
                        .child(ui::tile(toast.tone.icon(), 28., 14., Some(tone)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(u(sp::S1))
                                .pt(u(sp::S1))
                                .child(div().font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).child(toast.title.clone()))
                                .when(!toast.text.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(u(text::SM))
                                            .line_height(relative(leading::NORMAL))
                                            .text_color(theme::text_secondary())
                                            .child(toast.text.clone()),
                                    )
                                })
                                .when_some(toast.action.as_ref(), |d, action| {
                                    d.child(
                                        div().pt(u(sp::S3)).child(
                                            ui::button(SharedString::from(format!("toast-action-{id}")), action.label(), ButtonKind::Secondary, None, true).on_click(
                                                cx.listener(move |this, _, w, cx| {
                                                    cx.stop_propagation();
                                                    this.run_toast_action(id, w, cx);
                                                }),
                                            ),
                                        ),
                                    )
                                }),
                        )
                        .when(toast.tone == crate::workspace::ToastTone::Error, |t| {
                            t.child(ui::copy_button(format!("toast-copy-{id}"), format!("{}\n{}", toast.title, toast.text)))
                        })
                        .child(
                            ui::icon_button(SharedString::from(format!("toast-close-{id}")), IconName::Close, "Fermer")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_toast(id, cx);
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();
        div()
            .absolute()
            .right(u(sp::S7))
            .bottom(u(sp::S7))
            .w(u(380.))
            .flex()
            .flex_col()
            .gap(u(sp::S4))
            .children(toasts)
    }

    /// Fermer un projet où des agents travaillent : ils s'arrêtent avec lui,
    /// donc on demande. Échap annule, Entrée confirme.
    pub(crate) fn render_confirm_close(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let index = self.confirm_close.as_ref().and_then(|root| self.slots.iter().position(|s| &s.root == root));
        let name = index.map_or_else(String::new, |i| self.slots[i].name.clone());
        let agents = index.map_or(0, |i| self.agents_in(i));
        let body = format!(
            "{} : {} avec lui. Son journal garde tout.",
            if agents > 1 { format!("{agents} agents y travaillent") } else { "Un agent y travaille".to_owned() },
            if agents > 1 { "ils s’arrêtent" } else { "il s’arrête" },
        );
        confirm_dialog(
            "confirm-close",
            format!("Fermer {name} ?"),
            body,
            "Fermer et arrêter les agents",
            cx.listener(|this, _, _, cx| {
                this.confirm_close = None;
                cx.notify();
            }),
            cx.listener(|this, _, w, cx| this.confirm_close_project(w, cx)),
        )
    }

    /// Abandonner une intention depuis la barre latérale : on demande.
    pub(crate) fn render_confirm_abandon(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.confirm_abandon;
        let title = id.and_then(|id| self.engine.read(|s| s.intents.get(&id).map(|i| i.title()))).unwrap_or_default();
        confirm_dialog(
            "confirm-abandon",
            "Abandonner cette intention ?".to_owned(),
            format!("« {title} » : ses tâches ne seront pas lancées. Son fil reste lisible."),
            "Abandonner",
            cx.listener(|this, _, _, cx| {
                this.confirm_abandon = None;
                cx.notify();
            }),
            cx.listener(move |this, _, _, cx| {
                if let Some(id) = id {
                    this.abandon_intent(id, cx);
                }
            }),
        )
    }
}

impl Workspace {
    /// « ? » : tous les raccourcis, sur un voile ; Échap ou un clic à côté referme.
    pub(crate) fn render_shortcuts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("shortcuts-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme::bg_overlay())
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.shortcuts_open = false;
                cx.notify();
            }))
            .child(ui::fade_in(
                "shortcuts-fade",
                div()
                    .id("shortcuts")
                    .w(u(820.))
                    .max_h(relative(0.9))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S8))
                    .p(u(sp::S9))
                    .rounded(u(radius::XL))
                    .bg(theme::bg_raised())
                    .shadow(theme::shadow(3))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(ui::display("Raccourcis clavier", text::LG))
                            .child(ui::kbd_group(&["Échap"])),
                    )
                    .child(crate::shortcuts::columns()),
            ))
            .into_any_element()
    }

    /// Quitter pendant que des agents travaillent : ils s'arrêtent, on demande.
    pub(crate) fn render_confirm_quit(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let working: usize = (0..self.slots.len()).map(|i| self.agents_in(i)).sum();
        let body = format!(
            "{} : {} avec Atlas Editor et {} au prochain lancement. Fermer la fenêtre, elle, les laisse travailler en arrière-plan.",
            if working > 1 { format!("{working} agents travaillent") } else { "Un agent travaille".to_owned() },
            if working > 1 { "ils s’arrêtent" } else { "il s’arrête" },
            if working > 1 { "reprennent" } else { "reprend" },
        );
        confirm_dialog(
            "confirm-quit",
            "Quitter Atlas Editor ?".to_owned(),
            body,
            "Quitter",
            cx.listener(|this, _, _, cx| {
                this.confirm_quit = false;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| this.quit(true, cx)),
        )
    }

    /// Une réponse sans retour, demandée d'une touche ou d'un clic : on la fait confirmer.
    pub(crate) fn render_confirm_answer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let pending = self.confirm_answer.clone();
        let (label, intent_title) = pending
            .as_ref()
            .and_then(|p| {
                self.engine.read(|s| {
                    let d = s.decisions.get(&p.decision)?;
                    let label = d.answer_label(&p.answer).unwrap_or(&p.answer).to_owned();
                    let title = s.intent_of(d).and_then(|i| s.intents.get(&i)).map(|i| i.title());
                    Some((label, title))
                })
            })
            .unwrap_or_else(|| ("Confirmer".to_owned(), None));
        let named = intent_title.map(|t| format!("« {t} » : ")).unwrap_or_default();
        let body = match pending.as_ref().map(|p| p.answer.split('/').next().unwrap_or_default()) {
            Some("revert") => format!(
                "{named}ses fusions sont annulées par un commit sur la branche d’intégration, et ta branche suit. Les branches des tâches restent, pour reprendre plus tard."
            ),
            _ => format!("{named}ses tâches ne seront pas lancées et ses agents s’arrêtent. Son fil reste lisible."),
        };
        confirm_dialog(
            "confirm-answer",
            format!("{label} ?"),
            body,
            label,
            cx.listener(|this, _, _, cx| {
                this.confirm_answer = None;
                cx.notify();
            }),
            cx.listener(|this, _, w, cx| this.confirm_pending_answer(w, cx)),
        )
    }
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static>;

/// Un dialogue de confirmation : voile, carte en relief (ombre 3), titre en
/// une phrase, « Annuler » (Échap) et l'action qui détruit (Entrée).
fn confirm_dialog(
    id: &'static str,
    title: String,
    body: String,
    confirm: impl Into<SharedString>,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let on_cancel: std::rc::Rc<OnClick> = std::rc::Rc::new(Box::new(on_cancel));
    let scrim_cancel = on_cancel.clone();
    div()
        .id(SharedString::from(format!("{id}-scrim")))
        .absolute()
        .inset_0()
        .occlude()
        .bg(theme::bg_overlay())
        .flex()
        .items_center()
        .justify_center()
        .on_click(move |e, w, cx| scrim_cancel(e, w, cx))
        .child(ui::fade_in(
            SharedString::from(format!("{id}-fade")),
            div()
                .id(id)
                .w(u(DIALOG_W))
                .flex()
                .flex_col()
                .gap(u(sp::S7))
                .p(u(sp::S9))
                .rounded(u(radius::XL))
                .bg(theme::bg_raised())
                .shadow(theme::shadow(3))
                // Un clic dans le dialogue n'atteint pas le voile, qui l'annulerait.
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(sp::S4))
                        .child(ui::display(title, text::LG))
                        .child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(body)),
                )
                .child(
                    ui::actions([
                        ui::button(SharedString::from(format!("{id}-cancel")), "Annuler", ButtonKind::Secondary, Some("Échap"), false)
                            .on_click(move |e, w, cx| on_cancel(e, w, cx))
                            .into_any_element(),
                        ui::button(SharedString::from(format!("{id}-ok")), confirm, ButtonKind::Danger, Some("Entrée"), false)
                            .on_click(on_confirm)
                            .into_any_element(),
                    ])
                    .justify_end(),
                ),
        ))
        .into_any_element()
}

/// Pendant qu'un dossier est glissé au-dessus de la fenêtre : un voile bleu
/// et une phrase qui dit ce qui va se passer. Invisible le reste du temps, et
/// transparent aux clics.
pub(crate) fn file_drop_hint() -> impl IntoElement {
    div()
        .id("file-drop-hint")
        .absolute()
        .inset_0()
        .group("file-drop")
        .flex()
        .items_center()
        .justify_center()
        .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::bg_overlay()))
        .child(
            div()
                .invisible()
                .group_drag_over::<ExternalPaths>("file-drop", |s| s.visible())
                .flex()
                .items_center()
                .gap(u(sp::S5))
                .px(u(sp::S8))
                .py(u(sp::S6))
                .rounded(u(radius::XL))
                .bg(theme::bg_raised())
                .shadow(theme::shadow(3))
                .border_2()
                .border_dashed()
                .border_color(theme::action_primary())
                .child(ui::icon(IconName::Folder, 20., Tone::Accent.text()))
                .child(div().text_size(u(text::MD)).font_weight(FontWeight::MEDIUM).child("Dépose un dossier pour l’ouvrir comme projet, ou un fichier sur le champ pour le joindre")),
        )
}
