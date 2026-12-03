//! ZStatusBar : la barre d'état qui résume tout, en une ligne. La branche,
//! qui travaille, ce qui t'attend ; à droite, les jauges des abonnements.
//! Ce qui n'est pas mesuré n'y apparaît pas.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, FontWeight, Stateful, div, relative};
use zyvro_core::model::{Level, Usage};
use zyvro_core::{Action, Destination, IconName};

use crate::theme::{self, Identity, Tone, sp, u};
use crate::ui;
use crate::workspace::Workspace;

/// Hauteur de la barre (maquette : 30 px).
const STATUS_BAR_H: f32 = 24.0;
/// Largeur d'une jauge (maquette : 64 px).
const GAUGE_W: f32 = 64.0;
/// Un point d'état de la barre (maquette : 7 px).
const DOT: f32 = 7.0;

/// Un élément de la barre qui informe sans agir.
fn static_item(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S3)).h_full().px(u(sp::S4)).whitespace_nowrap()
}

/// Un élément cliquable : survol et pressé.
fn item(id: impl Into<ElementId>) -> Stateful<Div> {
    static_item(id)
        .cursor_pointer()
        .group(ui::HOVER)
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.bg(theme::bg_active()))
}

/// Un élément cliquable qui garde sa teinte au survol (ce qui t'attend).
fn item_tinted(id: impl Into<ElementId>) -> Stateful<Div> {
    static_item(id).cursor_pointer().hover(|s| s.bg(theme::bg_hover())).active(|s| s.bg(theme::bg_active()))
}

fn go(dest: Destination) -> impl Fn(&mut Workspace, &gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut Context<Workspace>) {
    move |this, _, w, cx| this.run(Action::Navigate(dest), w, cx)
}

impl Workspace {
    pub(crate) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let snap = &self.snapshot;
        let agents_label = match snap.agents_active {
            0 => "Aucun agent au travail".to_owned(),
            1 => "1 agent au travail".to_owned(),
            n => format!("{n} agents au travail"),
        };
        let waiting_label = match snap.waiting {
            1 => "1 attend ta décision".to_owned(),
            n => format!("{n} attendent ta décision"),
        };
        let now = Destination::Atelier;
        let zoom = self.zoom.percent();
        let rates = self.agents.rates();
        let pilot = self.engine.read(|s| s.autopilot.map(|p| format!("Pilote · {} / {} %", zyvro_core::quota::format_percent(p.spent(s, &rates).claude), p.budget)));

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(sp::S5))
            .h(u(STATUS_BAR_H))
            .px(u(sp::S2))
            .overflow_hidden()
            .bg(theme::bg_panel())
            .border_t_1()
            .border_color(theme::border_subtle())
            .text_size(u(11.5))
            .line_height(relative(1.))
            .text_color(theme::text_secondary())
            .font_features(theme::tabular())
            .when_some(snap.branch.clone(), |bar, branch| {
                bar.child(
                    static_item("sb-branch")
                        .font_family(theme::font_mono())
                        .tooltip(ui::tooltip("Branche du projet"))
                        .child(ui::icon(IconName::Branch, 13., theme::text_tertiary()))
                        .child(branch),
                )
            })
            .when(self.agents.paused() && self.agents.config().enabled, |bar| {
                bar.child(
                    item_tinted("sb-paused")
                        .text_color(Tone::Attention.text())
                        .tooltip(ui::tooltip("Plus aucun agent ne part dans ce projet. Clic : reprendre"))
                        .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleAgents, w, cx)))
                        .child(ui::icon(IconName::Pause, 12., Tone::Attention.solid()))
                        .child("Agents suspendus · Reprendre"),
                )
            })
            .child(
                item("sb-agents")
                    .tooltip(ui::tooltip_keys("Voir qui travaille", now.keys()))
                    .on_click(cx.listener(go(now)))
                    .child(disc(if snap.agents_active > 0 { Tone::Running.solid() } else { theme::text_disabled() }))
                    .child(agents_label),
            )
            .when(snap.waiting > 0, |bar| {
                bar.child(
                    item_tinted("sb-waiting")
                        .text_color(Tone::Attention.text())
                        .font_weight(FontWeight::MEDIUM)
                        .tooltip(ui::tooltip_keys("Aller à la première décision qui t’attend", &["Ctrl", "J"]))
                        .on_click(cx.listener(|this, _, w, cx| this.open_waiting(w, cx)))
                        .child(ui::dot(Some(Tone::Attention), false))
                        .child(waiting_label),
                )
            })
            .when_some(pilot, |bar, label| {
                bar.child(
                    item_tinted("sb-pilot")
                        .text_color(Tone::Accent.text())
                        .font_weight(FontWeight::MEDIUM)
                        .tooltip(ui::tooltip("Le pilote automatique mène la feuille de route : ce qu’il a consommé de ta semaine Claude sur son budget"))
                        .on_click(cx.listener(go(Destination::Roadmap)))
                        .child(ui::icon(IconName::Play, 13., Tone::Accent.text()))
                        .child(label),
                )
            })
            .child(div().flex_1().min_w(u(sp::S4)))
            // Une nouvelle version est téléchargée : un clic l'installe et relance Atlas Editor.
            .when_some(crate::updater::ready(), |bar, version| {
                bar.child(
                    item_tinted("sb-update")
                        .text_color(Tone::Accent.text())
                        .font_weight(FontWeight::MEDIUM)
                        .tooltip(ui::tooltip("Installe la mise à jour et relance Atlas Editor ; les sessions en cours reprennent leur conversation. Sinon, elle s’installe quand tu quittes Atlas Editor."))
                        .on_click(cx.listener(|this, _, _, cx| this.restart_for_update(cx)))
                        .child(ui::icon(IconName::Refresh, 13., Tone::Accent.text()))
                        .child(format!("Atlas Editor {version} · Redémarrer")),
                )
            })
            .child({
                let open = self.shells_open;
                let count = self.shells.read(cx).count();
                item("sb-shells")
                    .tooltip(ui::tooltip_keys(if open { "Cacher les shells" } else { "Les shells du projet, en bas de la fenêtre" }, &["Contrôle", "`"]))
                    .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleShells, w, cx)))
                    .child(ui::icon_hover(IconName::Terminal, 13., if open { Tone::Accent.text() } else { theme::text_tertiary() }, theme::text_primary()))
                    .child(if count > 0 { format!("Shells · {count}") } else { "Shells".to_owned() })
            })
            .when(self.dnd, |bar| {
                bar.child(
                    item("sb-dnd")
                        .tooltip(ui::tooltip("Aucune notification : clic pour les réactiver"))
                        .on_click(cx.listener(|this, _, w, cx| this.run(Action::ToggleDoNotDisturb, w, cx)))
                        .child(ui::icon_hover(IconName::BellOff, 13., theme::text_tertiary(), theme::text_primary()))
                        .child("Ne pas déranger"),
                )
            })
            .when(zoom != 100, |bar| {
                bar.child(
                    item("sb-zoom")
                        .tooltip(ui::tooltip_keys("Zoom de l’interface : clic pour revenir à 100 %", &["Ctrl", "0"]))
                        .on_click(cx.listener(|this, _, w, cx| this.run(Action::ZoomReset, w, cx)))
                        .child(format!("Zoom {zoom} %")),
                )
            })
            .when_some(snap.usage.clone(), |bar, usage| bar.children(usage_items(&usage, cx)))
    }
}

/// Un petit disque d'état.
fn disc(color: gpui_kit::Rgba) -> Div {
    div().flex_none().size(u(DOT)).rounded_full().bg(color)
}

/// Les jauges des abonnements : fines, la teinte du fournisseur, le pourcentage
/// en chasse fixe ; un seuil franchi prend la teinte de l'alerte.
fn usage_items(usage: &Usage, cx: &mut Context<Workspace>) -> Vec<Stateful<Div>> {
    let costs = Destination::Costs;
    let mut items = Vec::new();
    for (id, name, who, gauge) in [("sb-claude", "Claude", Identity::Claude, &usage.claude), ("sb-codex", "Codex", Identity::Gpt, &usage.codex)] {
        let Some((window, percent)) = gauge else { continue };
        let percent = *percent;
        let tone = match Level::of(percent) {
            Level::Calm => None,
            Level::Warn => Some(Tone::Drift),
            Level::Critical => Some(Tone::Danger),
        };
        let fill = tone.map_or(who.fg(), Tone::solid);
        items.push(
            item(id)
                .gap(u(sp::S4))
                .tooltip(ui::tooltip_keys(format!("{name} : {percent} % de la limite ({window}) utilisés"), costs.keys()))
                .on_click(cx.listener(go(costs)))
                .child(format!("{name} · {window}"))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .w(u(GAUGE_W))
                        .h(u(sp::S2))
                        .rounded_full()
                        .bg(theme::bg_active())
                        .overflow_hidden()
                        .child(div().absolute().left_0().top_0().bottom_0().w(relative(f32::from(percent.min(100)) / 100.)).rounded_full().bg(fill)),
                )
                .child(
                    div()
                        .font_family(theme::font_mono())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.map_or(theme::text_secondary(), Tone::text))
                        .child(format!("{percent} %")),
                ),
        );
    }
    items
}
