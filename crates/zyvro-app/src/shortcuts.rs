//! Tous les raccourcis de l'app, en un seul endroit : la carte des Réglages
//! et la fenêtre d'aide (« ? ») les montrent tels quels.

use gpui_kit::prelude::*;
use gpui_kit::{Div, div, relative};

use crate::theme::{self, leading, sp, text, u};
use crate::ui;

/// « puis » entre deux touches : un accord à deux temps (« G puis M »).
const THEN: &str = "puis";
/// Une colonne de raccourcis ne se serre pas sous cette largeur : deux colonnes à 100 %.
const COL_MIN_W: f32 = 340.;

/// Un raccourci : ce qu'il fait, puis ses touches.
type Shortcut = (&'static str, &'static [&'static str]);

/// Les raccourcis, par famille.
const SHORTCUTS: [(&str, &[Shortcut]); 6] = [
    (
        "Aller",
        &[
            ("Palette de commandes", &["Ctrl", "K"]),
            ("Nouvelle intention", &["Ctrl", "N"]),
            ("Ton tour : la décision suivante", &["Ctrl", "J"]),
            ("Maintenant", &["G", THEN, "N"]),
            ("Feuille de route", &["G", THEN, "F"]),
            ("Mémoire", &["G", THEN, "M"]),
            ("Coûts", &["G", THEN, "C"]),
            ("Réglages", &["Ctrl", ","]),
            ("Intention précédente, suivante", &["Alt", "↑", "↓"]),
            ("Revenir, repartir", &["Alt", "←", "→"]),
            ("Filtrer les intentions", &["Ctrl", "Maj", "F"]),
            ("Menu de l’application", &["Alt"]),
            ("Ces raccourcis", &["?"]),
        ],
    ),
    (
        "Décider et écrire",
        &[
            ("Répondre à la décision montrée", &["A", "L", "1", "2", "…"]),
            ("Décision précédente, suivante", &["[", "]"]),
            ("Voir le diff d’une revue", &["O"]),
            ("Revenir au champ", &["/"]),
            ("Envoyer au manager", &["Entrée"]),
            ("Aller à la ligne", &["Maj", "Entrée"]),
            ("Reprendre ton dernier message", &["↑"]),
            ("Chercher dans le fil ou la Mémoire", &["Ctrl", "F"]),
            ("Renommer l’intention", &["F2"]),
            ("Fermer, quitter un champ", &["Échap"]),
        ],
    ),
    ("Revue", &[("Fichier suivant, précédent", &["J", "K"]), ("Replier le fichier", &["O"]), ("Fermer la revue", &["Échap"])]),
    (
        "Projets",
        &[
            ("Ouvrir un projet", &["Ctrl", "O"]),
            ("Rouvrir le dernier fermé", &["Ctrl", "Maj", "T"]),
            ("Projet suivant", &["Contrôle", "Tab"]),
            ("Projet précédent", &["Contrôle", "Maj", "Tab"]),
            ("Aller au projet n, au dernier", &["Ctrl", "1…9"]),
            ("Copier le chemin du projet", &["Ctrl", "Maj", "C"]),
        ],
    ),
    (
        "Shells",
        &[
            ("Montrer les shells", &["Contrôle", "`"]),
            ("Nouveau shell", &["Contrôle", "Maj", "`"]),
            ("Copier, coller dans un shell", &["Contrôle", "Maj", "C", "V"]),
        ],
    ),
    (
        "Fenêtre",
        &[("Agrandir, réduire", &["Ctrl", "+", "−"]), ("Taille normale", &["Ctrl", "0"]), ("Quitter (les agents s’arrêtent)", &["Ctrl", "Q"])],
    ),
];

/// Les touches d'un raccourci : « Ctrl K », « G puis M ».
fn keys(keys: &'static [&'static str]) -> Div {
    div().flex().flex_none().items_center().gap(u(sp::S2)).children(keys.iter().map(|k| {
        if *k == THEN {
            div().px(u(sp::S1)).text_size(u(text::XS)).text_color(theme::text_disabled()).child(*k).into_any_element()
        } else {
            ui::kbd(crate::platform::key_label(k).to_string()).into_any_element()
        }
    }))
}

fn group(title: &'static str, items: &'static [Shortcut]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S2))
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
}

/// Tous les raccourcis, en deux colonnes qui se replient en une si la place manque.
pub(crate) fn columns() -> Div {
    let [aller, decider, revue, projets, shells, fenetre] = SHORTCUTS;
    let column = |groups: &[(&'static str, &'static [Shortcut])]| {
        div().flex().flex_col().gap(u(sp::S9)).flex_1().min_w(u(COL_MIN_W)).children(groups.iter().map(|(t, items)| group(t, items)))
    };
    div().flex().flex_wrap().gap_x(u(sp::S12)).gap_y(u(sp::S9)).child(column(&[aller, projets])).child(column(&[decider, revue, shells, fenetre]))
}
