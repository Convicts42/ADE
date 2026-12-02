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

/// Les pictos du champ du fil : mentionner une tâche, joindre un fichier.
pub const GLYPH_AT: &str = "mark/at.svg";
pub const GLYPH_CLIP: &str = "mark/clip.svg";

fn mark_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        "at.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8" r="2.6"/><path d="M10.6 8v1.1a1.9 1.9 0 0 0 3.8 0V8A6.4 6.4 0 1 0 11 13.4"/></svg>"##,
        "clip.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><path d="m13 7.6-5.1 5.1a3 3 0 0 1-4.3-4.3l5.4-5.4a2 2 0 0 1 2.9 2.9L6.6 11.2a1 1 0 0 1-1.4-1.4l4.6-4.6"/></svg>"##,
        _ => return None,
    })
}

pub const LOGO_PATH: &str = "logo.svg";

/// Les logos des fournisseurs, tels quels : l'éclat de Claude, la fleur
/// d'OpenAI pour Codex. Tracés de Simple Icons (simple-icons 16.39.0, CC0),
/// monochromes : la couleur vient de l'élément qui les affiche.
pub const BRAND_CLAUDE: &str = "brand/claude.svg";
pub const BRAND_CODEX: &str = "brand/codex.svg";

fn brand_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        "claude.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z"/></svg>"##,
        "codex.svg" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#000" d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/></svg>"##,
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
