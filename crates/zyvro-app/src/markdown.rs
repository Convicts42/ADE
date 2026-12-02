//! Un petit rendu Markdown, écrit à la main pour les messages du fil.
//!
//! Il couvre ce que le manager écrit vraiment : paragraphes, titres (rendus
//! en gras), listes à puces et numérotées, citations, filets, blocs de code,
//! et en ligne le **gras**, l'*italique*, le `code` et les liens. Ce qu'il ne
//! reconnaît pas reste du texte, tel quel : rien ne se perd.
//!
//! Les sauts de ligne simples sont gardés (c'est une conversation, pas un
//! document à refondre) ; une ligne vide sépare les paragraphes.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, SharedString, StyledText, UnderlineStyle, div, px, relative, svg};

use crate::assets::{Shape, shape_path};
use crate::theme::{self, sp, text, u};
use crate::ui;

// ---------------------------------------------------------------------------
// Modèle
// ---------------------------------------------------------------------------

/// Les styles d'un morceau de texte en ligne.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

/// Un morceau stylé du texte d'une ligne (plages en octets, triées, disjointes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub marks: Marks,
    pub link: Option<String>,
}

/// Du texte en ligne : le texte nu, débarrassé de ses marques, et ses styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<Span>,
}

/// Un bloc du message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Inline),
    /// Niveau (1 à 6) et texte.
    Heading(u8, Inline),
    /// Un élément de liste : `marker` vaut `None` pour une puce, sinon « 3. ».
    Item { marker: Option<String>, depth: usize, text: Inline },
    Code { lang: Option<String>, text: String },
    Quote(Inline),
    Rule,
}

// ---------------------------------------------------------------------------
// Blocs
// ---------------------------------------------------------------------------

/// Largeur d'une indentation en espaces (une tabulation en vaut quatre).
fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn fence_of(trimmed: &str) -> Option<&'static str> {
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn heading_of(trimmed: &str) -> Option<(u8, &str)> {
    let level = trimmed.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some((level as u8, rest.trim().trim_end_matches('#').trim_end()))
}

fn is_rule(trimmed: &str) -> bool {
    let marks: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && matches!(marks[0], '-' | '*' | '_') && marks.iter().all(|&c| c == marks[0])
}

fn bullet_of(trimmed: &str) -> Option<&str> {
    ["- ", "* ", "+ "].iter().find_map(|p| trimmed.strip_prefix(p)).map(str::trim)
}

fn ordered_of(trimmed: &str) -> Option<(String, &str)> {
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let after = &trimmed[digits..];
    let rest = after.strip_prefix(". ").or_else(|| after.strip_prefix(") "))?;
    Some((format!("{}.", &trimmed[..digits]), rest.trim()))
}

fn quote_of(trimmed: &str) -> Option<&str> {
    trimmed.strip_prefix('>').map(|r| r.strip_prefix(' ').unwrap_or(r))
}

/// La ligne ouvre-t-elle un autre bloc qu'un paragraphe ?
fn starts_block(trimmed: &str) -> bool {
    fence_of(trimmed).is_some()
        || heading_of(trimmed).is_some()
        || is_rule(trimmed)
        || bullet_of(trimmed).is_some()
        || ordered_of(trimmed).is_some()
        || quote_of(trimmed).is_some()
}

/// Découpe un message en blocs.
pub fn parse(src: &str) -> Vec<Block> {
    let lines: Vec<&str> = src.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        let indent = indent_of(line);
        if let Some(fence) = fence_of(trimmed) {
            let lang = trimmed[fence.len()..].trim();
            let mut body: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with(fence) {
                // Le code garde son indentation, moins celle de la clôture.
                let l = lines[i];
                let cut = l.char_indices().take_while(|(n, c)| *n < indent && c.is_whitespace()).count();
                body.push(&l[l.char_indices().nth(cut).map_or(l.len(), |(b, _)| b)..]);
                i += 1;
            }
            i += 1; // La clôture (ou la fin du message, si elle manque).
            blocks.push(Block::Code { lang: (!lang.is_empty()).then(|| lang.to_owned()), text: body.join("\n") });
            continue;
        }
        if let Some((level, rest)) = heading_of(trimmed) {
            blocks.push(Block::Heading(level, parse_inline(rest)));
            i += 1;
            continue;
        }
        if is_rule(trimmed) {
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }
        let item = bullet_of(trimmed).map(|r| (None, r)).or_else(|| ordered_of(trimmed).map(|(m, r)| (Some(m), r)));
        if let Some((marker, first)) = item {
            // Les lignes suivantes plus indentées (et qui n'ouvrent rien) prolongent l'élément.
            let mut text = vec![first.to_owned()];
            i += 1;
            while i < lines.len() {
                let next = lines[i];
                let t = next.trim();
                if t.is_empty() || starts_block(t) || indent_of(next) <= indent {
                    break;
                }
                text.push(t.to_owned());
                i += 1;
            }
            blocks.push(Block::Item { marker, depth: indent / 2, text: parse_inline(&text.join("\n")) });
            continue;
        }
        if quote_of(trimmed).is_some() {
            let mut text = Vec::new();
            while i < lines.len() {
                let Some(q) = quote_of(lines[i].trim()) else { break };
                text.push(q.trim_end());
                i += 1;
            }
            blocks.push(Block::Quote(parse_inline(&text.join("\n"))));
            continue;
        }
        let mut text = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty() || starts_block(t) {
                break;
            }
            text.push(t);
            i += 1;
        }
        blocks.push(Block::Paragraph(parse_inline(&text.join("\n"))));
    }
    blocks
}

// ---------------------------------------------------------------------------
// En ligne
// ---------------------------------------------------------------------------

/// Construit le texte nu et ses plages stylées, en fusionnant les voisines identiques.
#[derive(Default)]
struct Builder {
    out: Inline,
}

impl Builder {
    fn push(&mut self, s: &str, marks: Marks, link: Option<&str>) {
        if s.is_empty() {
            return;
        }
        let start = self.out.text.len();
        self.out.text.push_str(s);
        let end = self.out.text.len();
        if marks == Marks::default() && link.is_none() {
            return;
        }
        if let Some(last) = self.out.spans.last_mut()
            && last.range.end == start
            && last.marks == marks
            && last.link.as_deref() == link
        {
            last.range.end = end;
            return;
        }
        self.out.spans.push(Span { range: start..end, marks, link: link.map(str::to_owned) });
    }
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn is_space(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

/// Un lien `[texte](adresse)` au début de `rest` : (texte, adresse, longueur lue).
fn link_at(rest: &str) -> Option<(&str, &str, usize)> {
    let close = rest.find(']')?;
    let label = &rest[1..close];
    if label.contains('[') {
        return None;
    }
    let after = rest[close + 1..].strip_prefix('(')?;
    let end = after.find(')')?;
    let target = after[..end].split_whitespace().next().unwrap_or("").trim_start_matches('<').trim_end_matches('>');
    (!target.is_empty()).then_some((label, target, close + 2 + end + 1))
}

/// Une adresse nue (`https://…`) au début de `rest`, sans la ponctuation qui la suit.
fn bare_url(rest: &str) -> Option<&str> {
    if !(rest.starts_with("https://") || rest.starts_with("http://")) {
        return None;
    }
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(rest.len());
    let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '»', '\'']);
    (url.len() > "https://".len()).then_some(url)
}

/// Le texte en ligne : gras, italique, code, liens ; le reste tel quel.
pub fn parse_inline(src: &str) -> Inline {
    let mut b = Builder::default();
    let mut marks = Marks::default();
    // Le caractère qui a ouvert l'italique (`*` ou `_`) : seul lui le ferme.
    let mut italic_by: Option<char> = None;
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let c = rest.chars().next().unwrap_or_default();
        let prev = src[..i].chars().next_back();
        let next = rest[c.len_utf8()..].chars().next();
        match c {
            '\\' if next.is_some_and(|n| n.is_ascii_punctuation()) => {
                let n = next.unwrap_or_default();
                b.push(&n.to_string(), marks, None);
                i += 1 + n.len_utf8();
            }
            '`' => {
                let run = rest.chars().take_while(|&ch| ch == '`').count();
                let fence = &rest[..run];
                match rest[run..].find(fence) {
                    Some(end) if !rest[run + end + run..].starts_with('`') => {
                        let inner = &rest[run..run + end];
                        let inner = if inner.len() > 2 && inner.starts_with(' ') && inner.ends_with(' ') { &inner[1..inner.len() - 1] } else { inner };
                        b.push(inner, Marks { code: true, ..marks }, None);
                        i += run + end + run;
                    }
                    _ => {
                        b.push(fence, marks, None);
                        i += run;
                    }
                }
            }
            '*' if rest.starts_with("**") => {
                let after = rest[2..].chars().next();
                if marks.bold && !is_space(prev) {
                    marks.bold = false;
                    i += 2;
                } else if !marks.bold && !is_space(after) && rest[2..].contains("**") {
                    marks.bold = true;
                    i += 2;
                } else {
                    b.push("**", marks, None);
                    i += 2;
                }
            }
            '*' | '_' => {
                let closes = italic_by == Some(c) && !is_space(prev) && (c == '*' || !is_word(next));
                let opens = italic_by.is_none()
                    && !is_space(next)
                    && (c == '*' || !is_word(prev))
                    && rest[1..].char_indices().any(|(k, ch)| {
                        // Une fermeture plausible plus loin.
                        ch == c && !is_space(rest[..1 + k].chars().next_back()) && (c == '*' || !is_word(rest[1 + k + 1..].chars().next()))
                    });
                if closes {
                    marks.italic = false;
                    italic_by = None;
                } else if opens {
                    marks.italic = true;
                    italic_by = Some(c);
                } else {
                    b.push(&c.to_string(), marks, None);
                }
                i += 1;
            }
            '[' => match link_at(rest) {
                Some((label, target, len)) => {
                    b.push(label, marks, Some(target));
                    i += len;
                }
                None => {
                    b.push("[", marks, None);
                    i += 1;
                }
            },
            'h' if !is_word(prev) => match bare_url(rest) {
                Some(url) => {
                    b.push(url, marks, Some(url));
                    i += url.len();
                }
                None => {
                    b.push("h", marks, None);
                    i += 1;
                }
            },
            _ => {
                // Tout ce qui n'est pas une marque, d'un coup.
                let len = rest
                    .char_indices()
                    .skip(1)
                    .find(|&(_, ch)| matches!(ch, '\\' | '`' | '*' | '_' | '[' | 'h'))
                    .map_or(rest.len(), |(k, _)| k);
                b.push(&rest[..len], marks, None);
                i += len;
            }
        }
    }
    b.out
}

/// Le message sans ses marques, en une ligne : pour une notification, un aperçu.
pub fn plain_text(src: &str) -> String {
    parse(src)
        .iter()
        .map(|block| match block {
            Block::Paragraph(t) | Block::Heading(_, t) | Block::Quote(t) | Block::Item { text: t, .. } => t.text.replace('\n', " "),
            Block::Code { text, .. } => text.replace('\n', " "),
            Block::Rule => String::new(),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Le nombre de lignes qu'occupera le message, à peu près (`width` : caractères par ligne).
pub fn estimated_lines(src: &str, width: usize) -> usize {
    src.lines().map(|l| l.chars().count().div_ceil(width.max(1)).max(1)).sum()
}

// ---------------------------------------------------------------------------
// Rendu
// ---------------------------------------------------------------------------

/// Ce que le rendu sait de son contexte : la recherche en cours, le projet.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Le texte cherché (Ctrl+F) ; vide ou absent : pas de recherche.
    pub query: Option<String>,
    /// L'occurrence courante dans ce message (son rang), surlignée plus fort.
    pub current: Option<usize>,
    /// La racine du projet : les chemins qui y existent s'ouvrent d'un clic.
    pub root: Option<PathBuf>,
}

impl Options {
    fn query(&self) -> Option<&str> {
        self.query.as_deref().filter(|q| !q.trim().is_empty())
    }
}

/// Le message rendu, prêt à poser dans un conteneur qui fixe la taille et la couleur du texte.
/// `id` : unique dans le fil (les liens en ont besoin pour être cliquables).
pub fn render(id: impl Into<SharedString>, src: &str) -> Div {
    render_with(id, &parse(src), &Options::default())
}

/// Des blocs déjà découpés (pour n'en montrer qu'une partie).
pub fn render_blocks(id: impl Into<SharedString>, blocks: &[Block]) -> Div {
    render_with(id, blocks, &Options::default())
}

/// Des blocs, avec la recherche surlignée et les chemins du projet cliquables.
pub fn render_with(id: impl Into<SharedString>, blocks: &[Block], opts: &Options) -> Div {
    let id: SharedString = id.into();
    let mut prev: Option<&Block> = None;
    // Le rang de la prochaine occurrence trouvée, d'un bloc à l'autre.
    let mut seen = 0usize;
    let mut out: Vec<AnyElement> = Vec::with_capacity(blocks.len());
    for (n, block) in blocks.iter().enumerate() {
        let el_id = SharedString::from(format!("{id}-{n}"));
        let el = match block {
            Block::Paragraph(t) => div().child(inline(el_id, t, opts, &mut seen)),
            Block::Heading(level, t) => div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .when(*level <= 2, |d| d.text_size(u(text::MD)))
                .child(inline(el_id, t, opts, &mut seen)),
            Block::Item { marker, depth, text: t } => div()
                .flex()
                .items_start()
                .pl(u(*depth as f32 * sp::S7))
                .child(marker_el(marker.as_deref()))
                .child(div().flex_1().min_w_0().child(inline(el_id, t, opts, &mut seen))),
            Block::Code { lang, text: code } => code_view(el_id, lang.as_deref(), code, opts, &mut seen),
            Block::Quote(t) => div()
                .pl(u(sp::S5))
                .border_l_2()
                .border_color(theme::border_strong())
                .text_color(theme::text_secondary())
                .child(inline(el_id, t, opts, &mut seen)),
            Block::Rule => div().py(u(sp::S2)).child(div().h(u(1.)).w_full().bg(theme::hairline())),
        };
        // Les éléments d'une même liste se serrent ; les autres blocs respirent.
        let gap = match (prev, block) {
            (None, _) => 0.,
            (Some(Block::Item { .. }), Block::Item { .. }) => LIST_GAP,
            _ => sp::S5,
        };
        prev = Some(block);
        out.push(el.mt(u(gap)).into_any_element());
    }
    div().flex().flex_col().min_w_0().children(out)
}

/// Combien de fois `query` apparaît dans le message, tel qu'il s'affiche.
pub fn count_matches(src: &str, query: &str) -> usize {
    if query.trim().is_empty() {
        return 0;
    }
    parse(src)
        .iter()
        .map(|block| match block {
            Block::Paragraph(t) | Block::Heading(_, t) | Block::Quote(t) | Block::Item { text: t, .. } => find_all(&pad_code(t).text, query).len(),
            Block::Code { text, .. } => find_all(text, query).len(),
            Block::Rule => 0,
        })
        .sum()
}

/// Les occurrences de `query` dans `hay`, sans tenir compte de la casse (plages en octets).
pub fn find_all(hay: &str, query: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < hay.len() {
        let mut want = needle.iter();
        let mut end = None;
        let mut pending: Option<char> = want.next().copied();
        for (k, ch) in hay[i..].char_indices() {
            let mut ok = true;
            for low in ch.to_lowercase() {
                match pending {
                    Some(p) if p == low => pending = want.next().copied(),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
            if pending.is_none() {
                end = Some(i + k + ch.len_utf8());
                break;
            }
        }
        match end {
            Some(e) => {
                out.push(i..e);
                i = e;
            }
            None => i += hay[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    out
}

/// L'écart entre deux éléments d'une liste.
const LIST_GAP: f32 = 3.;
/// La colonne des puces et des numéros (« 10. » y tient).
const MARKER_WIDTH: f32 = sp::S7 + sp::S1;
/// Le repère d'une puce.
const BULLET: f32 = 6.;

/// La puce ou le numéro d'un élément de liste. Une espace
/// sans chasse donne au repère la hauteur d'une ligne : il s'y centre.
fn marker_el(marker: Option<&str>) -> Div {
    let base = div().flex().flex_none().items_center().min_w(u(MARKER_WIDTH));
    match marker {
        None => base
            .child(div().pl(u(sp::S1)).child(svg().path(shape_path(Shape::Diamond)).size(u(BULLET)).flex_none().text_color(theme::action_primary())))
            .child("\u{200B}"),
        Some(m) => base.text_color(theme::text_tertiary()).font_features(theme::tabular()).child(m.to_owned()),
    }
}

/// Un bloc de code : un puits mono, la langue en coin, « Copier » au survol.
fn code_view(id: SharedString, lang: Option<&str>, code: &str, opts: &Options, seen: &mut usize) -> Div {
    let group = SharedString::from(format!("code-{id}"));
    let base = syntax(code, lang);
    let marks = match_marks(code, opts, seen);
    let runs = merge_runs(code.len(), &base, &marks);
    let styled = StyledText::new(code.to_owned()).with_highlights(runs);
    div()
        .relative()
        .group(group.clone())
        .min_w_0()
        .bg(theme::bg_inset())
        .border_1()
        .border_color(theme::border_subtle())
        .rounded(u(theme::radius::MD))
        .pl(u(CODE_PAD_X))
        .pr(u(sp::S12))
        .py(u(sp::S4))
        .font_family(theme::font_mono())
        .text_size(u(text::SM))
        .line_height(relative(theme::leading::RELAXED))
        .text_color(theme::text_secondary())
        .child(styled)
        .child(
            div()
                .absolute()
                .top(u(sp::S3))
                .right(u(sp::S4))
                .flex()
                .items_center()
                .font_family(theme::FONT_SANS)
                .when_some(lang.filter(|l| !l.is_empty()), |d, l| {
                    d.child(
                        div()
                            .h(u(22.))
                            .flex()
                            .items_center()
                            .px(u(sp::S2))
                            .text_size(u(text::XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_disabled())
                            .group_hover(group.clone(), |s| s.invisible())
                            .child(l.to_owned()),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .map(|d| if ui::just_copied(&id) { d } else { d.invisible() })
                        .group_hover(group.clone(), |s| s.visible())
                        .child(ui::copy_button(id.clone(), code.to_owned()).bg(theme::bg_raised())),
                ),
        )
}

/// Le retrait horizontal d'un bloc de code (maquette : 14 px).
const CODE_PAD_X: f32 = 14.;

/// Les occurrences de la recherche dans un texte affiché, et leur surlignage ;
/// `seen` avance du nombre trouvé (le rang de la courante est dans `opts`).
fn match_marks(shown: &str, opts: &Options, seen: &mut usize) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(q) = opts.query() else { return Vec::new() };
    find_all(shown, q)
        .into_iter()
        .map(|r| {
            let current = opts.current == Some(*seen);
            *seen += 1;
            let bg = if current { theme::find_current() } else { theme::find_match() };
            (r, HighlightStyle { background_color: Some(ui::hsla(bg)), color: current.then(|| ui::hsla(theme::text_primary())), ..Default::default() })
        })
        .collect()
}

/// Superpose des surlignages (recherche) à des styles de base, en plages
/// disjointes et triées comme GPUI les veut : le surlignage l'emporte.
fn merge_runs(len: usize, base: &[(Range<usize>, HighlightStyle)], over: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, HighlightStyle)> {
    if over.is_empty() {
        return base.to_vec();
    }
    let mut cuts: Vec<usize> = base.iter().chain(over).flat_map(|(r, _)| [r.start, r.end]).filter(|&c| c <= len).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let at = |list: &[(Range<usize>, HighlightStyle)], a: usize| list.iter().find(|(r, _)| r.start <= a && a < r.end).map(|(_, s)| *s);
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let style = match (at(base, a), at(over, a)) {
            (None, None) => continue,
            (Some(s), None) | (None, Some(s)) => s,
            (Some(s), Some(o)) => s.highlight(o),
        };
        match out.last_mut() {
            Some((r, s)) if r.end == a && *s == style => r.end = b,
            _ => out.push((a..b, style)),
        }
    }
    out
}

/// Des mots-clés courants (Rust, TypeScript, Python) : assez pour que le code se lise.
const KEYWORDS: &[&str] = &[
    "pub", "struct", "enum", "fn", "let", "mut", "impl", "use", "mod", "for", "in", "if", "else", "match", "return", "self", "Self", "where", "trait",
    "const", "static", "async", "await", "move", "loop", "while", "break", "continue", "as", "ref", "type", "crate", "super", "dyn", "unsafe", "true",
    "false", "def", "class", "import", "from", "function", "var", "export", "new", "null", "None", "interface",
];
/// Des types primitifs, colorés comme des types.
const PRIMITIVES: &[&str] = &["usize", "isize", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64", "bool", "str", "char", "int", "float", "string", "number"];

/// Une coloration modeste, sans grammaire : mots-clés, types, chaînes,
/// commentaires, ponctuation. Les sorties de terminal restent sobres.
fn syntax(code: &str, lang: Option<&str>) -> Vec<(Range<usize>, HighlightStyle)> {
    let plain = matches!(lang.map(str::to_lowercase).as_deref(), Some("text" | "txt" | "console" | "sh" | "bash" | "shell" | "diff" | "md" | "markdown" | "log"));
    let hash_comments = matches!(lang.map(str::to_lowercase).as_deref(), Some("py" | "python" | "sh" | "bash" | "shell" | "toml" | "yaml" | "yml"));
    let color = |c: gpui_kit::Rgba| HighlightStyle { color: Some(ui::hsla(c)), ..Default::default() };
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < code.len() {
        let rest = &code[i..];
        let c = rest.chars().next().unwrap_or_default();
        if rest.starts_with("//") || (hash_comments && c == '#') {
            let end = rest.find('\n').map_or(code.len(), |k| i + k);
            out.push((i..end, color(theme::text_disabled())));
            i = end;
            continue;
        }
        if plain {
            i += c.len_utf8();
            continue;
        }
        if c == '"' || c == '\'' && lang.is_some_and(|l| !l.eq_ignore_ascii_case("rust") && !l.eq_ignore_ascii_case("rs")) {
            let mut k = i + 1;
            while k < code.len() && bytes[k] != c as u8 && bytes[k] != b'\n' {
                k += if bytes[k] == b'\\' { 2 } else { 1 };
            }
            let end = (k + 1).min(code.len());
            let end = (end..=code.len()).find(|&e| code.is_char_boundary(e)).unwrap_or(code.len());
            out.push((i..end, color(theme::syntax_string())));
            i = end;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let len = rest.find(|ch: char| !(ch.is_alphanumeric() || ch == '_')).unwrap_or(rest.len());
            let word = &rest[..len];
            let style = if KEYWORDS.contains(&word) {
                Some(theme::syntax_keyword())
            } else if PRIMITIVES.contains(&word) || word.chars().next().is_some_and(char::is_uppercase) {
                Some(theme::syntax_type())
            } else {
                Some(theme::text_primary())
            };
            if let Some(s) = style {
                out.push((i..i + len, color(s)));
            }
            i += len;
            continue;
        }
        if c.is_ascii_digit() {
            let len = rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')).unwrap_or(rest.len());
            out.push((i..i + len, color(theme::syntax_type())));
            i += len;
            continue;
        }
        if "{}()[]:;,<>.=&|!?+-*/".contains(c) {
            out.push((i..i + 1, color(theme::text_tertiary())));
        }
        i += c.len_utf8();
    }
    out
}

fn highlight(span: &Span) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    if span.marks.bold {
        style.font_weight = Some(FontWeight::SEMIBOLD);
        style.color = Some(ui::hsla(theme::text_primary()));
    }
    if span.marks.italic {
        style.font_style = Some(FontStyle::Italic);
    }
    if span.marks.code {
        style.color = Some(ui::hsla(theme::code_inline_fg()));
        style.background_color = Some(ui::hsla(theme::code_inline_bg()));
    }
    if span.link.is_some() {
        style.color = Some(ui::hsla(theme::text_link()));
    }
    style
}

/// Une espace fine insécable de part et d'autre du code en ligne : son fond
/// ne colle plus aux lettres voisines (GPUI ne sait pas rembourrer un surlignage).
fn pad_code(t: &Inline) -> Inline {
    const PAD: char = '\u{202F}';
    if !t.spans.iter().any(|s| s.marks.code) {
        return t.clone();
    }
    let mut text = String::with_capacity(t.text.len() + 6 * t.spans.len());
    let mut spans = Vec::with_capacity(t.spans.len());
    let mut at = 0;
    for s in &t.spans {
        text.push_str(&t.text[at..s.range.start]);
        let start = text.len();
        if s.marks.code {
            text.push(PAD);
        }
        text.push_str(&t.text[s.range.clone()]);
        if s.marks.code {
            text.push(PAD);
        }
        spans.push(Span { range: start..text.len(), marks: s.marks, link: s.link.clone() });
        at = s.range.end;
    }
    text.push_str(&t.text[at..]);
    Inline { text, spans }
}

/// Les mots qui ressemblent à un chemin de fichier (`src/textures/mod.rs`) : plages en octets.
pub fn path_candidates(text: &str) -> Vec<Range<usize>> {
    let is_path_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '\\');
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (k, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (is_path_char(c) && k < text.len(), start) {
            (true, None) => start = Some(k),
            (false, Some(s)) => {
                let word = text[s..k].trim_end_matches(['.', ',', ';', ':']);
                // Un nom de fichier : une extension courte après un nom qui commence par une lettre
                // (`README.md`, `src/textures/mod.rs`) ; l'existence dans le projet tranche ensuite.
                let file = word.rsplit(['/', '\\']).next().and_then(|last| last.rsplit_once('.')).is_some_and(|(name, ext)| {
                    !name.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic())
                });
                let looks = file
                    && !word.starts_with('/')
                    && !word.contains("//")
                    && word.chars().next().is_some_and(|c| c.is_alphabetic() || c == '.' || c == '_');
                if looks {
                    out.push(s..s + word.len());
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Combien de temps on se fie à ce qu'on sait de l'existence d'un fichier.
const EXISTS_TTL: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    /// Les chemins déjà regardés : le fil se redessine souvent, le disque n'est pas relu à chaque image.
    static EXISTS: std::cell::RefCell<std::collections::HashMap<PathBuf, (bool, std::time::Instant)>> = Default::default();
}

/// Le chemin `rel` existe-t-il sous `root` ? (Un chemin qui sort du projet ne compte pas.)
fn existing(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    if rel.split('/').any(|part| part == "..") {
        return None;
    }
    let full = root.join(&rel);
    let found = EXISTS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((ok, at)) = cache.get(&full)
            && at.elapsed() < EXISTS_TTL
        {
            return *ok;
        }
        if cache.len() > 512 {
            cache.clear();
        }
        let ok = full.is_file();
        cache.insert(full.clone(), (ok, std::time::Instant::now()));
        ok
    });
    found.then_some(full)
}

/// Où mène un clic dans le texte.
enum Target {
    Web(String),
    File(PathBuf),
}

/// Du texte en ligne : ses styles par plages, la recherche surlignée ; les liens
/// web et les chemins du projet s'ouvrent au clic.
fn inline(id: SharedString, t: &Inline, opts: &Options, seen: &mut usize) -> AnyElement {
    let t = &pad_code(t);
    let mut base: Vec<(Range<usize>, HighlightStyle)> = t.spans.iter().map(|s| (s.range.clone(), highlight(s))).collect();
    let mut targets: Vec<(Range<usize>, Target)> =
        t.spans.iter().filter_map(|s| s.link.clone().filter(|l| l.starts_with("https://") || l.starts_with("http://")).map(|l| (s.range.clone(), Target::Web(l)))).collect();
    // Les chemins du projet : soulignés, couleur de lien, cliquables.
    if let Some(root) = &opts.root {
        for r in path_candidates(&t.text) {
            if targets.iter().any(|(tr, _)| tr.start < r.end && r.start < tr.end) {
                continue;
            }
            let Some(full) = existing(root, &t.text[r.clone()]) else { continue };
            let style = HighlightStyle {
                color: Some(ui::hsla(theme::text_link())),
                underline: Some(UnderlineStyle { thickness: px(1.), color: Some(ui::hsla(theme::text_link())), wavy: false }),
                ..Default::default()
            };
            base = merge_runs(t.text.len(), &base, &[(r.clone(), style)]);
            targets.push((r, Target::File(full)));
        }
    }
    targets.sort_by_key(|(r, _)| r.start);
    let marks = match_marks(&t.text, opts, seen);
    let runs = merge_runs(t.text.len(), &base, &marks);
    let styled = StyledText::new(t.text.clone()).with_highlights(runs).with_font_family_overrides(
        t.spans.iter().filter(|s| s.marks.code).map(|s| (s.range.clone(), SharedString::new_static(theme::font_mono()))).collect::<Vec<_>>(),
    );
    if targets.is_empty() {
        return styled.into_any_element();
    }
    let ranges = targets.iter().map(|(r, _)| r.clone()).collect();
    let targets: Vec<Target> = targets.into_iter().map(|(_, t)| t).collect();
    InteractiveText::new(id, styled)
        .on_click(ranges, move |ix, _, cx| match targets.get(ix) {
            Some(Target::Web(url)) => cx.open_url(url),
            Some(Target::File(path)) => cx.open_with_system(path),
            None => {}
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(t: &Inline) -> Vec<(&str, Marks)> {
        t.spans.iter().map(|s| (&t.text[s.range.clone()], s.marks)).collect()
    }

    const BOLD: Marks = Marks { bold: true, italic: false, code: false };
    const ITALIC: Marks = Marks { bold: false, italic: true, code: false };
    const CODE: Marks = Marks { bold: false, italic: false, code: true };

    #[test]
    fn paragraphes_separes_par_une_ligne_vide() {
        let blocks = parse("Première ligne\nsuite du paragraphe\n\nDeuxième paragraphe");
        assert_eq!(blocks.len(), 2);
        let Block::Paragraph(p) = &blocks[0] else { panic!("paragraphe attendu") };
        assert_eq!(p.text, "Première ligne\nsuite du paragraphe");
    }

    #[test]
    fn code_en_ligne_rembourre() {
        let t = pad_code(&parse_inline("voir `few` et **gras**"));
        assert_eq!(t.text, "voir \u{202F}few\u{202F} et gras");
        assert_eq!(spans(&t), vec![("\u{202F}few\u{202F}", CODE), ("gras", BOLD)]);
    }

    #[test]
    fn gras_italique_code() {
        let t = parse_inline("Un **mot** et *un autre* puis `code_ici` fin");
        assert_eq!(t.text, "Un mot et un autre puis code_ici fin");
        assert_eq!(spans(&t), vec![("mot", BOLD), ("un autre", ITALIC), ("code_ici", CODE)]);
    }

    #[test]
    fn soulignes_dans_les_identifiants_restent() {
        let t = parse_inline("la fonction snake_case_name et _ceci_");
        assert_eq!(t.text, "la fonction snake_case_name et ceci");
        assert_eq!(spans(&t), vec![("ceci", ITALIC)]);
    }

    #[test]
    fn marques_orphelines_restent_du_texte() {
        let t = parse_inline("2 * 3 = 6, et **pas fermé, et `pas fermé");
        assert_eq!(t.text, "2 * 3 = 6, et **pas fermé, et `pas fermé");
        assert!(t.spans.is_empty());
    }

    #[test]
    fn echappements() {
        let t = parse_inline(r"un \*astérisque\* littéral");
        assert_eq!(t.text, "un *astérisque* littéral");
        assert!(t.spans.is_empty());
    }

    #[test]
    fn liens() {
        let t = parse_inline("voir [la doc](https://exemple.org/a) ou https://exemple.org/b.");
        assert_eq!(t.text, "voir la doc ou https://exemple.org/b.");
        let links: Vec<(&str, &str)> = t.spans.iter().map(|s| (&t.text[s.range.clone()], s.link.as_deref().unwrap_or(""))).collect();
        assert_eq!(links, vec![("la doc", "https://exemple.org/a"), ("https://exemple.org/b", "https://exemple.org/b")]);
    }

    #[test]
    fn italique_dans_le_gras() {
        let t = parse_inline("**tout *ici* gras**");
        assert_eq!(t.text, "tout ici gras");
        assert_eq!(spans(&t), vec![("tout ", BOLD), ("ici", Marks { bold: true, italic: true, code: false }), (" gras", BOLD)]);
    }

    #[test]
    fn listes() {
        let blocks = parse("- un\n- deux\n  suite de deux\n  - imbriqué\n\n1. premier\n2) second");
        assert_eq!(blocks.len(), 5);
        assert!(matches!(&blocks[0], Block::Item { marker: None, depth: 0, .. }));
        let Block::Item { text, .. } = &blocks[1] else { panic!() };
        assert_eq!(text.text, "deux\nsuite de deux");
        assert!(matches!(&blocks[2], Block::Item { marker: None, depth: 1, .. }));
        assert!(matches!(&blocks[3], Block::Item { marker: Some(m), .. } if m == "1."));
        assert!(matches!(&blocks[4], Block::Item { marker: Some(m), .. } if m == "2."));
    }

    #[test]
    fn blocs_de_code() {
        let blocks = parse("Avant\n```rust\nfn main() {\n    let x = **1**;\n}\n```\nAprès");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1], Block::Code { lang: Some("rust".into()), text: "fn main() {\n    let x = **1**;\n}".into() });
        // Une clôture qui manque : le code va jusqu'au bout.
        let open = parse("```\nreste");
        assert_eq!(open, vec![Block::Code { lang: None, text: "reste".into() }]);
    }

    #[test]
    fn titres_citations_filets() {
        let blocks = parse("# Titre\n## Sous-titre ##\n> cité\n> encore\n---\n#pas un titre");
        assert!(matches!(&blocks[0], Block::Heading(1, t) if t.text == "Titre"));
        assert!(matches!(&blocks[1], Block::Heading(2, t) if t.text == "Sous-titre"));
        assert!(matches!(&blocks[2], Block::Quote(t) if t.text == "cité\nencore"));
        assert_eq!(blocks[3], Block::Rule);
        assert!(matches!(&blocks[4], Block::Paragraph(t) if t.text == "#pas un titre"));
    }

    #[test]
    fn un_gras_en_debut_de_ligne_n_est_ni_puce_ni_filet() {
        let blocks = parse("**Important** : à lire");
        let Block::Paragraph(p) = &blocks[0] else { panic!("paragraphe attendu") };
        assert_eq!(spans(p), vec![("Important", BOLD)]);
    }

    #[test]
    fn recherche_sans_casse() {
        assert_eq!(find_all("Cache LRU, le cache borné", "cache"), vec![0..5, 14..19]);
        assert_eq!(find_all("Éviction et éviction", "ÉVICTION").len(), 2);
        assert!(find_all("rien", "").is_empty());
        assert_eq!(count_matches("Le **cache** :\n\n```rust\nlet cache = 1;\n```", "cache"), 2);
    }

    #[test]
    fn chemins_reperes() {
        let t = "Voir src/textures/mod.rs, puis viewer/ui.rs et README.md. Pas https://a.b/c.rs ni 1/2 ni 13.5 ni fin.";
        let found: Vec<&str> = path_candidates(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(found, vec!["src/textures/mod.rs", "viewer/ui.rs", "README.md"]);
    }

    #[test]
    fn surlignages_superposes() {
        let bold = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let mark = HighlightStyle { background_color: Some(ui::hsla(theme::find_match())), ..Default::default() };
        let runs = merge_runs(10, &[(2..6, bold)], &[(4..8, mark)]);
        let cuts: Vec<Range<usize>> = runs.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(cuts, vec![2..4, 4..6, 6..8]);
    }

    #[test]
    fn texte_brut_et_lignes() {
        assert_eq!(plain_text("**Fait** :\n- `a`\n- b"), "Fait : a b");
        assert_eq!(estimated_lines("court\n\n".repeat(3).as_str(), 80), 6);
        assert_eq!(estimated_lines(&"x".repeat(250), 100), 3);
    }
}
