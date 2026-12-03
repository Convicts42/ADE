//! Les décisions : la carte « Ton tour », ancrée au-dessus du champ du fil
//! (et posée telle quelle dans « Maintenant »), puis la ligne compacte qui en
//! garde la trace une fois tranchée.
//!
//! Chaque décision a la même forme : ce qui est demandé, par qui, pourquoi,
//! quel risque, la commande exacte s'il y en a une, et les réponses en un clic
//! — chacune avec sa touche quand la carte reçoit le clavier.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Rgba, SharedString, Svg, div, relative};
use zyvro_core::decision::{Decision, DecisionKind, Variant};
use zyvro_core::ids::{DecisionId, IntentId};
use zyvro_core::{Actor, IconName};

use crate::markdown;
use crate::theme::{self, Tone, leading, radius, sp, text, u};
use crate::ui::{self, ButtonKind, PillLead};
use crate::workspace::Workspace;

/// Taille de l'icône d'une ligne d'événement.
pub(crate) const EVENT_ICON: f32 = 12.;
/// Rayon des cartes du fil (ZDS `--radius-lg`).
pub(crate) const CARD_RADIUS: f32 = radius::LG;
/// La colonne des réponses de la carte « Ton tour » (maquette : 176 px, un peu plus
/// pour « Toujours dans ce projet »).
const ACTIONS_WIDTH: f32 = 192.;
/// Largeur minimale d'une réponse proposée (tuile de choix).
const CHOICE_MIN_WIDTH: f32 = 160.;
/// Au plus autant de faits sous le titre : la carte reste lisible d'un coup d'œil.
const FACTS_SHOWN: usize = 3;
/// Le retrait gauche de la carte (ZDS : 16 px, comme à droite).
const CARD_PAD_LEFT: f32 = 16.;
/// Les flèches du pager (« 2 sur 3 ») : petites, elles tiennent dans la ligne du sur-titre.
const PAGER_BUTTON: f32 = 22.;
/// La place gardée à droite d'une commande pour « Copier », qui s'y pose au survol.
const COPY_ROOM: f32 = 72.;

/// Une ligne d'événement : petite, discrète, une icône devant. Ce qui s'est
/// passé (décision tranchée, permissions, travail en cours), pas la conversation.
pub(crate) fn event_line(lead: impl IntoElement, content: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(sp::S4))
        .min_w_0()
        .text_size(u(text::SM))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_tertiary())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(u(EVENT_ICON))
                .h(u(text::SM * leading::NORMAL))
                .child(lead),
        )
        .child(div().flex_1().min_w_0().child(content))
}

/// L'icône d'une ligne d'événement.
pub(crate) fn event_icon(name: IconName, color: Rgba) -> Svg {
    ui::icon(name, EVENT_ICON, color)
}

/// Le nom court d'un genre de décision, pour le sur-titre (« Permission », « Question »).
fn kind_word(kind: DecisionKind) -> &'static str {
    match kind {
        DecisionKind::PermShell | DecisionKind::PermEdit | DecisionKind::PermWeb => "Permission",
        DecisionKind::Question => "Question",
        DecisionKind::Review => "Revue",
        DecisionKind::Merge => "Fusion",
        DecisionKind::Budget => "Budget dépassé",
        DecisionKind::Fail => "Échec",
        DecisionKind::Quota => "Usage Claude",
        DecisionKind::Plan => "Plan à lancer",
        DecisionKind::Delivery => "Livraison",
        DecisionKind::Stuck => "Chien de garde",
    }
}

/// L'icône du sur-titre.
fn kind_icon(kind: DecisionKind) -> IconName {
    match kind {
        DecisionKind::PermShell | DecisionKind::PermEdit | DecisionKind::PermWeb => IconName::Lock,
        other => ui::decision_style(other).0,
    }
}

/// L'ordre dans lequel les décisions passent sur la carte « Ton tour » : ce
/// qui bloque un agent d'abord (permission, question), puis ce qui lance ou
/// clôt du travail.
pub(crate) fn turn_rank(kind: DecisionKind) -> u8 {
    match kind {
        DecisionKind::PermShell | DecisionKind::PermEdit | DecisionKind::PermWeb => 0,
        DecisionKind::Question => 1,
        DecisionKind::Fail | DecisionKind::Stuck => 2,
        DecisionKind::Budget => 3,
        DecisionKind::Merge | DecisionKind::Review => 4,
        DecisionKind::Plan => 5,
        DecisionKind::Delivery => 6,
        DecisionKind::Quota => 7,
    }
}

/// Qui a demandé, accordé au genre : « demandée par T-4 », « posée par le manager ».
fn requested(d: &Decision) -> String {
    let verb = match d.kind {
        DecisionKind::Question => "posée",
        // Atlas Editor les présente, mais c'est le travail du manager.
        DecisionKind::Plan => return "proposé par le manager".to_owned(),
        DecisionKind::Delivery => return "prête à valider".to_owned(),
        _ => "demandée",
    };
    let who = match (&d.task, &d.requested_by) {
        (Some(task), _) => task.to_string(),
        (None, Actor::Manager) => "le manager".to_owned(),
        (None, Actor::System) => "Atlas Editor".to_owned(),
        (None, Actor::Human) => "toi".to_owned(),
        (None, other) => other.label(),
    };
    format!("{verb} par {who}")
}

/// Depuis quand, à la seconde près sous la minute (« il y a 40 s »).
fn since(at: u64, now: u64) -> String {
    match now.saturating_sub(at) / 1000 {
        0..=9 => "à l’instant".to_owned(),
        s @ 10..=59 => format!("il y a {s} s"),
        _ => ui::ago(at, now),
    }
}

/// Le risque annoncé par le fait « Risque », en une pastille : mot et teinte.
fn risk_of(text: &str) -> (&'static str, Tone) {
    let first = text.split(|c: char| !c.is_alphabetic()).find(|w| !w.is_empty()).unwrap_or("").to_lowercase();
    match first.as_str() {
        "aucun" | "aucune" | "nul" | "faible" | "minime" | "bas" => ("Risque faible", Tone::Success),
        "moyen" | "modéré" | "modere" | "limité" => ("Risque moyen", Tone::Attention),
        "élevé" | "eleve" | "fort" | "important" | "critique" | "haut" => ("Risque élevé", Tone::Danger),
        _ => ("Risque", Tone::Neutral),
    }
}

/// Les faits qui ne se lisent pas déjà ailleurs sur la carte.
/// L'ordre des faits sur une carte : ce qui fait décider d'abord.
fn fact_rank(label: &str) -> u8 {
    match label {
        "Relecture" => 0,
        "Vérifications" => 1,
        "Changements" => 2,
        "Journal" => 9,
        _ => 5,
    }
}

fn shown_fact(label: &str) -> bool {
    !matches!(label, "Pourquoi" | "Risque" | "Tâches" | "Budget") && !label.starts_with("T-")
}

/// Comment se présente une carte de décision.
pub(crate) struct TurnCtx {
    /// Ancrée au-dessus du champ : « Ton tour » en sur-titre, ombre de carte flottante.
    pub anchored: bool,
    /// Elle reçoit le clavier : ses touches s'affichent.
    pub keys: bool,
    /// « 2 sur 3 » et les flèches, quand plusieurs décisions attendent dans le fil.
    pub pager: Option<(usize, usize, IntentId)>,
    /// Une carte du fil la porte déjà en entier (plan, livraison) : une ligne
    /// suffit, avec « Voir » qui y mène (l'élément du fil où défiler).
    pub compact: Option<usize>,
    /// Le titre de la tâche qui demande.
    pub task_title: Option<String>,
    pub now: u64,
}

impl Workspace {
    /// Une décision ouverte, dans « Maintenant » : la carte « Ton tour », posée.
    pub(crate) fn decision_card(&self, d: &Decision, task_title: Option<String>, keys: bool, now: u64, cx: &mut Context<Self>) -> AnyElement {
        self.turn_card(d, TurnCtx { anchored: false, keys, pager: None, compact: None, task_title, now }, cx)
    }

    /// La carte d'une décision qui t'attend.
    pub(crate) fn turn_card(&self, d: &Decision, ctx: TurnCtx, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id;
        let keys = ctx.keys;
        let key = |k: &Option<String>| k.clone().filter(|_| keys);

        // Sur-titre : « TON TOUR · PERMISSION », qui demande et depuis quand.
        let kind = if ctx.anchored { format!("Ton tour · {}", kind_word(d.kind)) } else { kind_word(d.kind).to_owned() };
        let eyebrow = div()
            .flex()
            .items_center()
            .gap(u(sp::S5))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(sp::S3))
                    .text_size(u(text::XS))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Tone::Attention.solid())
                    .child(ui::icon(kind_icon(d.kind), 14., Tone::Attention.solid()))
                    .child(kind.to_uppercase()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{id}-who")))
                    .min_w_0()
                    .truncate()
                    .text_size(u(text::XS))
                    .text_color(theme::text_disabled())
                    // La tâche qui demande, en entier, au survol de « demandée par T-4 ».
                    .when_some(ctx.task_title.clone(), |w, title| w.tooltip(ui::tooltip(title)))
                    .child(format!("{} · {}", requested(d), since(d.created_at, ctx.now))),
            );

        // Le pager et la recommandation, au-dessus des réponses (ou à droite du sur-titre).
        let recommended = d.choices.iter().any(|c| c.recommended) && d.kind != DecisionKind::Question;
        let pager = ctx.pager.map(|(at, n, intent)| self.turn_pager(at, n, intent, cx));
        let top_right = (pager.is_some() || recommended).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(u(sp::S5))
                .h(u(sp::S7))
                .children(pager)
                .when(recommended, |r| {
                    r.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S3))
                            .text_size(u(text::XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Tone::Accent.solid())
                            .child(div().size(u(6.)).rounded_full().bg(Tone::Accent.solid()))
                            .child("Recommandé"),
                    )
                })
        });

        if let Some(target) = ctx.compact {
            return self.turn_compact(d, eyebrow, top_right, target, keys, cx);
        }

        // Titre et risque.
        let risk = d.facts.iter().find(|f| f.label == "Risque").map(|f| {
            let (word, tone) = risk_of(&f.text);
            div().id(SharedString::from(format!("{id}-risk"))).tooltip(ui::tooltip(f.text.clone())).child(ui::state_pill(word, Some(tone), PillLead::None))
        });
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(sp::S4))
            .gap_y(u(sp::S2))
            .mt(u(sp::S5))
            .child(div().min_w_0().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).text_color(theme::text_primary()).child(d.title.clone()))
            .children(risk);

        // Pourquoi : le fait, sinon le texte de la demande (une permission s'explique toujours).
        let why_fact = d.facts.iter().find(|f| f.label == "Pourquoi").map(|f| f.text.clone());
        let body = d.body.clone().filter(|b| !b.trim().is_empty());
        let (why, body) = match (why_fact, body) {
            (Some(w), b) => (Some(w), b.filter(|_| d.kind == DecisionKind::Question)),
            (None, Some(b)) if d.kind.is_permission() => (Some(markdown::plain_text(&b)), None),
            (None, b) => (None, b),
        };
        let line = |label: String, value: String| {
            div()
                .flex()
                .items_baseline()
                .gap(u(sp::S4))
                .min_w_0()
                .text_size(u(text::SM))
                .line_height(relative(leading::NORMAL))
                .child(div().flex_none().text_size(u(text::XS)).font_weight(FontWeight::MEDIUM).text_color(theme::text_disabled()).child(label))
                .child(div().min_w_0().text_color(theme::text_secondary()).child(value))
        };
        let mut details: Vec<AnyElement> = Vec::new();
        if let Some(w) = why {
            details.push(line("Pourquoi".to_owned(), w).into_any_element());
        }
        // Ce qui fait décider passe d'abord (verdict du relecteur, vérifications), puis le reste.
        let mut facts: Vec<&zyvro_core::decision::Fact> = d.facts.iter().filter(|f| shown_fact(&f.label)).collect();
        facts.sort_by_key(|f| fact_rank(&f.label));
        for f in facts.into_iter().take(FACTS_SHOWN) {
            if f.label == "Journal" {
                // Le journal d'un agent : un clic le montre dans son dossier.
                let path = std::path::PathBuf::from(&f.text);
                let name = path.file_name().map_or_else(|| f.text.clone(), |n| n.to_string_lossy().into_owned());
                details.push(
                    line(f.label.clone(), name)
                        .id(SharedString::from(format!("{id}-journal")))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.8))
                        .tooltip(ui::tooltip(format!("{} · clic : le montrer dans son dossier", f.text)))
                        .on_click(move |_, _, cx| cx.reveal_path(&path))
                        .into_any_element(),
                );
            } else {
                details.push(line(f.label.clone(), f.text.clone()).into_any_element());
            }
        }
        if let Some(b) = body {
            details.push(
                div()
                    .text_size(u(text::SM))
                    .line_height(relative(leading::RELAXED))
                    .text_color(theme::text_secondary())
                    .child(markdown::render(format!("{id}-body"), &b))
                    .into_any_element(),
            );
        }
        let command = d.command.as_ref().map(|c| {
            let group = SharedString::from(format!("{id}-cmd"));
            let copied = ui::just_copied(&group);
            ui::inset()
                .relative()
                .group(group.clone())
                .flex()
                .items_start()
                .gap(u(sp::S5))
                .mt(u(sp::S6))
                .pl(u(sp::S6))
                .pr(u(COPY_ROOM))
                .py(u(sp::S4))
                .font_family(theme::font_mono())
                .text_size(u(text::SM))
                .line_height(relative(leading::NORMAL))
                .text_color(theme::text_primary())
                .child(div().flex_none().text_color(Tone::Accent.solid()).child("$"))
                .child(div().flex_1().min_w_0().child(c.clone()))
                // « Copier » au survol, posé sur le puits sans pousser la commande.
                .child(
                    div()
                        .absolute()
                        .top(u(sp::S3))
                        .right(u(sp::S3))
                        .font_family(theme::FONT_SANS)
                        .when(!copied, |d| d.invisible())
                        .group_hover(group.clone(), |s| s.visible())
                        .child(ui::copy_button(group.clone(), c.clone()).bg(theme::bg_raised())),
                )
        });

        // Les réponses : une question propose des tuiles ; le reste, une colonne de boutons.
        let tiles = d.kind == DecisionKind::Question && !d.choices.is_empty();
        let choice_tiles = tiles.then(|| {
            div().flex().flex_wrap().gap(u(sp::S4)).mt(u(sp::S6)).children(d.choices.iter().map(|c| {
                let answer = c.key.clone();
                div()
                    .id(SharedString::from(format!("{id}-{}", c.key)))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(u(CHOICE_MIN_WIDTH))
                    .gap(u(sp::S2))
                    .px(u(sp::S6))
                    .py(u(sp::S5))
                    .rounded(u(radius::LG))
                    .border_1()
                    .cursor_pointer()
                    .map(|b| {
                        if c.recommended {
                            b.border_color(Tone::Accent.border()).bg(theme::accent_wash()).hover(|s| s.border_color(theme::focus_ring()))
                        } else {
                            b.border_color(theme::transparent()).bg(theme::bg_hover()).hover(|s| s.bg(theme::bg_active()))
                        }
                    })
                    .active(|s| s.bg(theme::bg_selected()))
                    .on_click(cx.listener(move |this, _, _, cx| this.answer_choice(id, &answer, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S4))
                            .when(keys, |h| h.child(ui::kbd(c.key.clone())))
                            .child(div().flex_1().min_w_0().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).child(c.label.clone()))
                            .when(c.recommended, |h| {
                                h.child(div().flex_none().text_size(u(text::XS)).font_weight(FontWeight::MEDIUM).text_color(Tone::Accent.solid()).child("Recommandé"))
                            }),
                    )
                    .when(!c.text.is_empty(), |b| {
                        b.child(div().text_size(u(text::XS)).line_height(relative(leading::NORMAL)).text_color(theme::text_tertiary()).child(c.text.clone()))
                    })
            }))
        });
        let mut buttons: Vec<AnyElement> = Vec::new();
        if !tiles {
            for c in &d.choices {
                let answer = c.key.clone();
                let (kind, icon) = if c.recommended { (ButtonKind::Primary, Some(IconName::Check)) } else { (ButtonKind::Secondary, None) };
                buttons.push(
                    ui::button_wide(SharedString::from(format!("{id}-{}", c.key)), icon, c.label.clone(), kind, keys.then_some(c.key.as_str()))
                        .on_click(cx.listener(move |this, _, _, cx| this.answer_choice(id, &answer, cx)))
                        .into_any_element(),
                );
            }
        }
        let task = d.task;
        for a in &d.actions {
            let answer = a.id.clone();
            let label = action_label(d, &a.id, &a.label);
            let kind = ButtonKind::from(a.variant);
            let icon = (a.variant == Variant::Primary && d.kind.is_permission()).then_some(IconName::Check);
            buttons.push(
                ui::button_wide(SharedString::from(format!("{id}-{}", a.id)), icon, label, kind, key(&a.key).as_deref())
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, task, w, cx)))
                    .into_any_element(),
            );
        }
        if let Some(task) = task.filter(|_| matches!(d.kind, DecisionKind::Review | DecisionKind::Merge)) {
            buttons.push(
                ui::button_wide(SharedString::from(format!("{id}-open")), Some(IconName::Eye), "Voir le diff", ButtonKind::Ghost, keys.then_some("O"))
                    .on_click(cx.listener(move |this, _, w, cx| this.go_review(task, w, cx)))
                    .into_any_element(),
            );
        }

        // Sans colonne de boutons (une question), le pager se range au bout du sur-titre
        // et les tuiles prennent toute la largeur.
        let (eyebrow, top_right) = if buttons.is_empty() {
            (eyebrow.child(div().flex_1()).children(top_right), None)
        } else {
            (eyebrow, top_right)
        };
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(eyebrow)
            .child(title)
            .when(!details.is_empty(), |c| c.child(div().flex().flex_col().gap(u(sp::S2)).mt(u(sp::S3)).children(details)))
            .children(command)
            .children(choice_tiles)
            .children((d.kind == DecisionKind::Question && !d.choices.is_empty()).then(|| self.nuance_row(id, cx)));
        let inner = if buttons.is_empty() {
            div().flex().child(left)
        } else {
            div()
                .flex()
                .items_start()
                .gap(u(sp::S9))
                .child(left)
                .child(div().flex().flex_col().flex_none().w(u(ACTIONS_WIDTH)).gap(u(sp::S4)).children(top_right).children(buttons))
        };
        turn_frame(ctx.anchored).child(inner.pl(u(CARD_PAD_LEFT)).pr(u(sp::S7)).pt(u(sp::S7 - 2.)).pb(u(sp::S7))).into_any_element()
    }

    /// Sous les réponses d'une question : « Ajouter une précision », puis un
    /// champ ; la précision part avec la réponse choisie (et entre au savoir).
    fn nuance_row(&self, id: DecisionId, cx: &mut Context<Self>) -> AnyElement {
        match self.nuance.as_ref().filter(|n| n.decision == id) {
            Some(n) => div()
                .mt(u(sp::S5))
                .flex()
                .flex_col()
                .gap(u(sp::S2))
                .child(ui::input_frame(n.focused, false).px(u(sp::S5)).py(u(sp::S3)).child(gpui_kit::base::input::Input::new(&n.input)))
                .child(ui::meta("Choisis ta réponse ci-dessus : la précision part avec elle."))
                .into_any_element(),
            None => div()
                .mt(u(sp::S4))
                .flex()
                .child(
                    ui::button(SharedString::from(format!("{id}-nuance")), "Ajouter une précision", ButtonKind::Ghost, None, true)
                        .on_click(cx.listener(move |this, _, w, cx| this.open_nuance(id, w, cx))),
                )
                .into_any_element(),
        }
    }

    /// Une décision qu'une carte du fil porte déjà (plan, livraison) : une
    /// ligne, sa réponse principale, et « Voir » qui mène à la carte.
    fn turn_compact(&self, d: &Decision, eyebrow: Div, top_right: Option<Div>, target: usize, keys: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id;
        let title = match d.kind {
            DecisionKind::Plan => {
                let n = d.facts.iter().filter(|f| f.label.starts_with("T-")).count();
                format!("Lancer le plan de {} ?", ui::plural(n, "tâche"))
            }
            // Un jalon livré incomplet : on le continue, ou on valide quand même.
            DecisionKind::Delivery if d.actions.iter().any(|a| a.id.starts_with("continue/")) => {
                "Il manque des critères au jalon : continue-le, ou valide quand même".to_owned()
            }
            DecisionKind::Delivery => "Le travail est livré : valide-le pour clore l’intention".to_owned(),
            _ => d.title.clone(),
        };
        let primary = d.actions.iter().find(|a| a.variant == Variant::Primary).map(|a| {
            let answer = a.id.clone();
            ui::button(SharedString::from(format!("{id}-turn-{}", a.id)), a.label.clone(), ButtonKind::Primary, a.key.as_deref().filter(|_| keys), false)
                .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, None, w, cx)))
        });
        let see = ui::button(SharedString::from(format!("{id}-see")), "Voir", ButtonKind::Ghost, None, false).on_click(cx.listener(move |this, _, _, cx| {
            this.thread_scroll.scroll_to_top_of_item(target);
            cx.notify();
        }));
        turn_frame(true)
            .child(
                // Le sur-titre sur toute la largeur (le pager à son bout), puis le titre et les réponses.
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S2))
                    .pl(u(CARD_PAD_LEFT))
                    .pr(u(sp::S6))
                    .pt(u(sp::S6))
                    .pb(u(sp::S5))
                    .child(eyebrow.pr(u(sp::S2)).child(div().flex_1()).children(top_right))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S5))
                            .child(div().flex_1().min_w_0().truncate().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(title))
                            .child(see)
                            .children(primary),
                    ),
            )
            .into_any_element()
    }

    /// « 2 sur 3 » et les flèches qui passent d'une décision à l'autre.
    fn turn_pager(&self, at: usize, n: usize, intent: IntentId, cx: &mut Context<Self>) -> Div {
        let arrow = |id: &'static str, glyph: &'static str, hint: &'static str, delta: isize, cx: &mut Context<Self>| {
            ui::glyph_button(id, glyph, PAGER_BUTTON)
                .tooltip(ui::tooltip(hint))
                .on_click(cx.listener(move |this, _, _, cx| this.step_turn(intent, delta, cx)))
        };
        div()
            .flex()
            .items_center()
            .gap(u(sp::S1))
            .child(arrow("turn-prev", "‹", "Décision précédente", -1, cx))
            .child(div().text_size(u(text::XS)).font_features(theme::tabular()).text_color(theme::text_tertiary()).child(format!("{} sur {n}", at + 1)))
            .child(arrow("turn-next", "›", "Décision suivante", 1, cx))
    }
}

/// Le libellé d'une réponse, dit simplement (« Abandonner » plutôt que « Abandonner l'intention »).
fn action_label(d: &Decision, id: &str, label: &str) -> String {
    if id.starts_with("revert/") {
        "Annuler les fusions".to_owned()
    } else if d.kind == DecisionKind::Plan && id.starts_with("drop") {
        "Abandonner".to_owned()
    } else {
        label.to_owned()
    }
}

/// Le cadre de la carte (`.ui-card--attention`) : bordure ambre pleine,
/// anneau intérieur ambre discret ; ancrée sous le fil, elle flotte.
fn turn_frame(anchored: bool) -> Div {
    div()
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .bg(theme::bg_raised())
        .rounded(u(CARD_RADIUS))
        .border_1()
        .border_color(theme::turn_ring())
        .when(anchored, |d| {
            d.shadow(vec![gpui_kit::BoxShadow {
                color: ui::hsla(theme::bg_overlay()),
                offset: gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(8.)),
                blur_radius: gpui_kit::px(24.),
                spread_radius: gpui_kit::px(0.),
                inset: false,
            }])
        })
        .child(div().absolute().inset_0().rounded(u(CARD_RADIUS - 1.)).border_1().border_color(theme::attention_ring()))
}

/// Qui a tranché, en un mot.
pub(crate) fn resolver(by: &zyvro_core::Actor) -> String {
    match by {
        zyvro_core::Actor::Human => "toi".to_owned(),
        zyvro_core::Actor::System => "Atlas Editor".to_owned(),
        other => other.label(),
    }
}

/// Une décision tranchée, en une ligne discrète : la question et sa réponse.
pub(crate) fn resolved_line(d: &Decision, now: u64) -> AnyElement {
    let Some(r) = &d.resolution else { return div().into_any_element() };
    let (icon, tone) = ui::decision_style(d.kind);
    let expired = r.answer == zyvro_core::tools::EXPIRED;
    let answer = if expired { "sans objet".to_owned() } else { r.label.clone() };
    let note = r.note.clone().filter(|_| r.by != zyvro_core::Actor::Human || !expired);
    event_line(
        event_icon(icon, if expired { theme::text_tertiary() } else { tone.text() }),
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(sp::S3))
            .child(div().text_color(theme::text_disabled()).child(kind_word(d.kind)))
            .child(div().text_color(theme::text_secondary()).child(d.title.clone()))
            .child(div().text_color(theme::text_disabled()).child("→"))
            .child(div().font_weight(FontWeight::MEDIUM).text_color(if expired { theme::text_tertiary() } else { theme::text_primary() }).child(answer))
            .child(div().text_color(theme::text_disabled()).child(format!("· {}, {}", resolver(&r.by), ui::ago(r.at, now))))
            .when_some(note, |row, note| row.child(div().w_full().text_size(u(text::XS)).child(note))),
    )
    .into_any_element()
}

/// Les identifiants des décisions ouvertes d'une intention, dans l'ordre de « Ton tour ».
pub(crate) fn turn_order(s: &zyvro_core::ProjectState, intent: IntentId) -> Vec<DecisionId> {
    let mut open: Vec<&Decision> = s.open_decisions().filter(|d| s.intent_of(d) == Some(intent)).collect();
    open.sort_by_key(|d| (turn_rank(d.kind), d.created_at));
    open.into_iter().map(|d| d.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risque_en_un_mot() {
        assert_eq!(risk_of("Aucun : lecture seule, quelques secondes.").0, "Risque faible");
        assert_eq!(risk_of("Élevé — écrit hors du dépôt").1, Tone::Danger);
        assert_eq!(risk_of("Moyen").1, Tone::Attention);
        assert_eq!(risk_of("Dépend du réseau").0, "Risque");
    }

    #[test]
    fn ce_qui_bloque_passe_avant() {
        assert!(turn_rank(DecisionKind::PermShell) < turn_rank(DecisionKind::Question));
        assert!(turn_rank(DecisionKind::Question) < turn_rank(DecisionKind::Plan));
        assert!(turn_rank(DecisionKind::Plan) < turn_rank(DecisionKind::Delivery));
    }
}
