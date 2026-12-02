//! Ressources embarquées : les icônes sont générées à la demande à partir de
//! leurs tracés (aucun fichier à livrer), plus quelques formes pleines et le logo.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};
use zyvro_core::IconName;

/// Chemin d'une icône : son index et l'épaisseur de trait (en centièmes de px),
/// compensée selon la taille comme dans le design system.
pub fn icon_path(name: IconName, size: f32) -> SharedString {
    let stroke = if size <= 12.0 {
        190
    } else if size <= 14.0 {
        165
    } else if size <= 16.0 {
        150
    } else if size <= 20.0 {
        135
    } else {
        120
    };
    format!("icon/{}/{stroke}.svg", name.index()).into()
}

/// Formes pleines des points d'état.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Diamond,
    Triangle,
}

pub fn shape_path(shape: Shape) -> &'static str {
    match shape {
        Shape::Diamond => "shape/diamond.svg",
        Shape::Triangle => "shape/triangle.svg",
    }
}

/// Pictos des boutons de fenêtre (grille de 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowGlyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

pub fn window_glyph_path(glyph: WindowGlyph) -> &'static str {
    match glyph {
        WindowGlyph::Minimize => "win/minimize.svg",
        WindowGlyph::Maximize => "win/maximize.svg",
        WindowGlyph::Restore => "win/restore.svg",
        WindowGlyph::Close => "win/close.svg",
    }
}

fn window_glyph_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        "minimize.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.2" stroke-linecap="round"><path d="M1 5h8"/></svg>"##,
        "maximize.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.2"><rect x="1" y="1" width="8" height="8" rx="2"/></svg>"##,
        "restore.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.2"><rect x="1" y="3" width="6" height="6" rx="1.5"/><path d="M3 3V2.5A1.5 1.5 0 0 1 4.5 1h3A1.5 1.5 0 0 1 9 2.5v3A1.5 1.5 0 0 1 7.5 7H7"/></svg>"##,
        "close.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000" stroke-width="1.2" stroke-linecap="round"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7"/></svg>"##,
        _ => return None,
    })
}

/// Les marques des fournisseurs (maquette Atelier) : l'éclat de Claude, l'hexagone de Codex.
pub const MARK_CLAUDE: &str = "mark/claude.svg";
pub const MARK_CODEX: &str = "mark/codex.svg";
/// Les pictos du champ du fil : mentionner une tâche, joindre un fichier.
pub const GLYPH_AT: &str = "mark/at.svg";
pub const GLYPH_CLIP: &str = "mark/clip.svg";

fn mark_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        "at.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8" r="2.6"/><path d="M10.6 8v1.1a1.9 1.9 0 0 0 3.8 0V8A6.4 6.4 0 1 0 11 13.4"/></svg>"##,
        "clip.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><path d="m13 7.6-5.1 5.1a3 3 0 0 1-4.3-4.3l5.4-5.4a2 2 0 0 1 2.9 2.9L6.6 11.2a1 1 0 0 1-1.4-1.4l4.6-4.6"/></svg>"##,
        "claude.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.7" stroke-linecap="round"><path d="M8 2.2v3.3M8 10.5v3.3M2.2 8h3.3M10.5 8h3.3M3.9 3.9l2.3 2.3M9.8 9.8l2.3 2.3M12.1 3.9 9.8 6.2M6.2 9.8l-2.3 2.3"/></svg>"##,
        "codex.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.8 13.4 4.9v6.2L8 14.2 2.6 11.1V4.9Z" stroke-width="1.5"/><path d="m6 6.4 2 1.6-2 1.6M8.8 10h1.6" stroke-width="1.4"/></svg>"##,
        _ => return None,
    })
}

pub const LOGO_PATH: &str = "logo.svg";

/// Les marques des fournisseurs, dans leur tuile (maquette Atelier) : l'étoile
/// de Claude, l'hexagone de Codex.
pub const BRAND_CLAUDE: &str = "brand/claude.svg";
pub const BRAND_CODEX: &str = "brand/codex.svg";

fn brand_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        "claude.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.7" stroke-linecap="round"><path d="M8 2.2v3.3M8 10.5v3.3M2.2 8h3.3M10.5 8h3.3M3.9 3.9l2.3 2.3M9.8 9.8l2.3 2.3M12.1 3.9 9.8 6.2M6.2 9.8l-2.3 2.3"/></svg>"##,
        "codex.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.8 13.4 4.9v6.2L8 14.2 2.6 11.1V4.9Z" stroke-width="1.5"/><path d="m6 6.4 2 1.6-2 1.6M8.8 10h1.6" stroke-width="1.4"/></svg>"##,
        _ => return None,
    })
}

const LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 32 32"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#3EE5F8"/><stop offset=".55" stop-color="#2E7CFF"/><stop offset="1" stop-color="#8A33FF"/></linearGradient></defs><rect x=".25" y=".25" width="31.5" height="31.5" rx="8" fill="#14161C" stroke="#2A2F3A" stroke-width=".5"/><path d="M7.5 7.5H24.5V10.4L12.6 21.1H16V24H7.5V21.4L19.2 10.4H7.5Z" fill="#fff"/><circle cx="21.7" cy="21.3" r="3.4" fill="none" stroke="url(#g)" stroke-width="2.8"/></svg>"##;

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO_PATH {
            return Ok(Some(Cow::Borrowed(LOGO_SVG.as_bytes())));
        }
        if let Some(rest) = path.strip_prefix("brand/") {
            return Ok(brand_svg(rest).map(|svg| Cow::Borrowed(svg.as_bytes())));
        }
        if let Some(rest) = path.strip_prefix("mark/") {
            return Ok(mark_svg(rest).map(|svg| Cow::Borrowed(svg.as_bytes())));
        }
        if let Some(rest) = path.strip_prefix("win/") {
            return Ok(window_glyph_svg(rest).map(|svg| Cow::Borrowed(svg.as_bytes())));
        }
        if let Some(rest) = path.strip_prefix("shape/") {
            let svg = match rest {
                "diamond.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M4 .3L7.7 4 4 7.7.3 4z" fill="#000"/></svg>"##,
                "triangle.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M4 .5L7.8 7.5H.2z" fill="#000"/></svg>"##,
                _ => return Ok(None),
            };
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        if let Some(rest) = path.strip_prefix("icon/") {
            let Some((index, stroke)) = rest.trim_end_matches(".svg").split_once('/') else {
                return Ok(None);
            };
            let (Ok(index), Ok(stroke)) = (index.parse::<usize>(), stroke.parse::<u32>()) else {
                return Ok(None);
            };
            let Some(name) = IconName::from_index(index) else {
                return Ok(None);
            };
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"##,
                f64::from(stroke) / 100.0,
                crate::icons::path(name)
            );
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        Ok(None)
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
