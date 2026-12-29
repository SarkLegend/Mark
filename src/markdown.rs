use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use syntect::highlighting::{
    Color, FontStyle, HighlightIterator, HighlightState, Highlighter, ScopeSelectors,
    StyleModifier, Theme, ThemeItem, ThemeSettings,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME: OnceLock<Theme> = OnceLock::new();

const BASE16_OCEAN_DARK_RULES: &[(&str, [u8; 3], Option<FontStyle>)] = &[
    ("variable.parameter.function", [0xC0, 0xC5, 0xCE], None),
    ("comment, punctuation.definition.comment", [0x65, 0x73, 0x7E], None),
    ("punctuation.definition.string, punctuation.definition.variable, punctuation.definition.parameters, punctuation.definition.array", [0xC0, 0xC5, 0xCE], None),
    ("keyword.operator", [0xC0, 0xC5, 0xCE], None),
    ("keyword", [0xB4, 0x8E, 0xAD], None),
    ("variable, variable.other.dollar.only.js", [0xBF, 0x61, 0x6A], None),
    ("entity.name.function, meta.require, support.function.any-method, variable.function", [0x8F, 0xA1, 0xB3], None),
    ("support.class, entity.name.class, entity.name.type.class", [0xEB, 0xCB, 0x8B], None),
    ("meta.class", [0xEF, 0xF1, 0xF5], None),
    ("keyword.other.special-method", [0x8F, 0xA1, 0xB3], None),
    ("storage", [0xB4, 0x8E, 0xAD], None),
    ("support.function", [0x96, 0xB5, 0xB4], None),
    ("string, constant.other.symbol, entity.other.inherited-class", [0xA3, 0xBE, 0x8C], None),
    ("constant.numeric", [0xD0, 0x87, 0x70], None),
    ("constant", [0xD0, 0x87, 0x70], None),
    ("entity.name.tag", [0xBF, 0x61, 0x6A], None),
    ("entity.other.attribute-name", [0xD0, 0x87, 0x70], None),
    ("entity.other.attribute-name.id, punctuation.definition.entity", [0x8F, 0xA1, 0xB3], None),
    ("meta.selector", [0xB4, 0x8E, 0xAD], None),
    ("markup.heading punctuation.definition.heading, entity.name.section", [0x8F, 0xA1, 0xB3], Some(FontStyle::empty())),
    ("keyword.other.unit", [0xD0, 0x87, 0x70], None),
    ("markup.bold, punctuation.definition.bold", [0xEB, 0xCB, 0x8B], Some(FontStyle::BOLD)),
    ("markup.italic, punctuation.definition.italic", [0xB4, 0x8E, 0xAD], Some(FontStyle::ITALIC)),
    ("markup.raw.inline", [0xA3, 0xBE, 0x8C], None),
    ("string.other.link", [0xBF, 0x61, 0x6A], None),
    ("meta.link", [0xD0, 0x87, 0x70], None),
    ("meta.image", [0xD0, 0x87, 0x70], None),
    ("markup.list", [0xBF, 0x61, 0x6A], None),
    ("markup.quote", [0xD0, 0x87, 0x70], None),
    ("meta.separator", [0xC0, 0xC5, 0xCE], None),
    ("markup.inserted", [0xA3, 0xBE, 0x8C], None),
    ("markup.deleted", [0xBF, 0x61, 0x6A], None),
    ("markup.changed", [0xB4, 0x8E, 0xAD], None),
    ("markup.ignored", [0x4F, 0x5B, 0x66], None),
    ("markup.untracked", [0x4F, 0x5B, 0x66], None),
    ("constant.other.color", [0x96, 0xB5, 0xB4], None),
    ("string.regexp", [0x96, 0xB5, 0xB4], None),
    ("constant.character.escape", [0x96, 0xB5, 0xB4], None),
    ("punctuation.section.embedded, variable.interpolation", [0xAB, 0x79, 0x67], None),
    ("invalid.illegal", [0xBF, 0x61, 0x6A], None),
];

fn base16_ocean_dark_theme() -> Theme {
    let scopes = BASE16_OCEAN_DARK_RULES
        .iter()
        .map(|&(sel, [r, g, b], font_style)| ThemeItem {
            scope: ScopeSelectors::from_str(sel).expect("valid base16-ocean.dark selector"),
            style: StyleModifier {
                foreground: Some(Color { r, g, b, a: 0xFF }),
                background: None,
                font_style,
            },
        })
        .collect();
    Theme {
        name: Some("Base16 Ocean Dark".into()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(Color {
                r: 0xC0,
                g: 0xC5,
                b: 0xCE,
                a: 0xFF,
            }),
            background: Some(Color {
                r: 0x2B,
                g: 0x30,
                b: 0x3B,
                a: 0xFF,
            }),
            ..ThemeSettings::default()
        },
        scopes,
    }
}

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    THEME.get_or_init(base16_ocean_dark_theme)
}

#[derive(Debug, Clone, PartialEq)]
pub struct MarkdownDoc {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlign {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    Paragraph {
        runs: Vec<InlineRun>,
    },
    CodeBlock {
        idx: usize,
        lang: String,
        raw: String,
        lines: Arc<[Vec<CodeSpan>]>,
    },
    BlockQuote {
        blocks: Vec<Block>,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    Table {
        alignments: Vec<TableAlign>,
        headers: Vec<Vec<InlineRun>>,
        rows: Vec<Vec<Vec<InlineRun>>>,
    },
    DisplayMath {
        raw: String,
        pretty: String,
    },
    ThematicBreak,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub math: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeSpan {
    pub text: String,
    pub color: [f32; 4],
    pub bold: bool,
    pub italic: bool,
}

pub fn is_safe_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('/') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
    {
        return true;
    }
    !lower.contains(':')
}

fn fence_marker(trimmed_start: &str) -> Option<(char, usize)> {
    let mut chars = trimmed_start.chars();
    let ch = chars.next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed_start.chars().take_while(|&c| c == ch).count();
    if count >= 3 {
        Some((ch, count))
    } else {
        None
    }
}

pub fn normalize_latex_delimiters(input: &str) -> Cow<'_, str> {
    if !input.contains('\\') {
        return Cow::Borrowed(input);
    }

    let mut out = String::with_capacity(input.len());
    let mut fence: Option<(char, usize)> = None;
    let mut inline_ticks: Option<usize> = None;

    for raw_line in input.split_inclusive('\n') {
        let trimmed = raw_line.trim_start_matches(' ');
        let leading_spaces = raw_line.len() - trimmed.len();

        if let Some((f_char, f_len)) = fence {
            out.push_str(raw_line);
            if leading_spaces <= 3 {
                if let Some((c, len)) = fence_marker(trimmed) {
                    let rest = trimmed[len..].trim();
                    if c == f_char && len >= f_len && rest.is_empty() {
                        fence = None;
                    }
                }
            }
            continue;
        }

        if raw_line.trim().is_empty() {
            inline_ticks = None;
            out.push_str(raw_line);
            continue;
        }

        if inline_ticks.is_none() && leading_spaces <= 3 {
            if let Some((c, len)) = fence_marker(trimmed) {
                let info = &trimmed[len..];
                if c != '`' || !info.contains('`') {
                    fence = Some((c, len));
                    out.push_str(raw_line);
                    continue;
                }
            }
        }

        let bytes = raw_line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                out.push_str(&raw_line[i..i + run]);
                inline_ticks = match inline_ticks {
                    Some(open) if open == run => None,
                    Some(open) => Some(open),
                    None => Some(run),
                };
                i += run;
                continue;
            }

            if inline_ticks.is_none() && bytes[i] == b'\\' && i + 1 < bytes.len() {
                match bytes[i + 1] {
                    b'\\' => {
                        out.push_str("\\\\");
                        i += 2;
                        continue;
                    }
                    b'[' | b']' => {
                        out.push_str("$$");
                        i += 2;
                        continue;
                    }
                    b'(' | b')' => {
                        out.push('$');
                        i += 2;
                        continue;
                    }
                    _ => {}
                }
            }

            let ch = raw_line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    Cow::Owned(out)
}

#[derive(Clone, Copy)]
enum FenceContainer {
    Quote,
    List(usize),
}

#[derive(Clone, Copy)]
struct LineCursor<'a> {
    rest: &'a str,
    col: usize,
    virtual_spaces: usize,
}

impl<'a> LineCursor<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            rest: line.strip_suffix('\r').unwrap_or(line),
            col: 0,
            virtual_spaces: 0,
        }
    }

    fn is_blank(&self) -> bool {
        self.virtual_spaces == 0 && self.rest.bytes().all(|b| matches!(b, b' ' | b'\t'))
    }

    fn peek_spaces(&self) -> usize {
        let mut spaces = self.virtual_spaces;
        let mut col = self.col;
        for b in self.rest.bytes() {
            match b {
                b' ' => {
                    spaces += 1;
                    col += 1;
                }
                b'\t' => {
                    let step = 4 - (col % 4);
                    spaces += step;
                    col += step;
                }
                _ => break,
            }
        }
        spaces
    }

    fn consume_cols(&mut self, mut n: usize) {
        while n > 0 {
            if self.virtual_spaces > 0 {
                self.virtual_spaces -= 1;
                self.col += 1;
                n -= 1;
                continue;
            }
            match self.rest.as_bytes().first().copied() {
                Some(b' ') => {
                    self.rest = &self.rest[1..];
                    self.col += 1;
                    n -= 1;
                }
                Some(b'\t') => {
                    let step = 4 - (self.col % 4);
                    self.rest = &self.rest[1..];
                    if step <= n {
                        self.col += step;
                        n -= step;
                    } else {
                        self.col += n;
                        self.virtual_spaces = step - n;
                        n = 0;
                    }
                }
                _ => break,
            }
        }
    }

    fn consume_all_spaces(&mut self) {
        self.col += self.virtual_spaces;
        self.virtual_spaces = 0;
        loop {
            match self.rest.as_bytes().first().copied() {
                Some(b' ') => {
                    self.rest = &self.rest[1..];
                    self.col += 1;
                }
                Some(b'\t') => {
                    let step = 4 - (self.col % 4);
                    self.rest = &self.rest[1..];
                    self.col += step;
                }
                _ => break,
            }
        }
    }

    fn try_quote(&mut self) -> bool {
        let indent = self.peek_spaces();
        if indent > 3 {
            return false;
        }
        let saved = *self;
        self.consume_all_spaces();
        if let Some(after) = self.rest.strip_prefix('>') {
            self.rest = after;
            self.col += 1;
            if self.peek_spaces() > 0 {
                self.consume_cols(1);
            }
            true
        } else {
            *self = saved;
            false
        }
    }

    fn try_list_marker(&mut self) -> Option<usize> {
        let indent = self.peek_spaces();
        if indent > 3 {
            return None;
        }
        let saved = *self;
        self.consume_all_spaces();
        if is_thematic_break(self.rest) {
            *self = saved;
            return None;
        }
        let bytes = self.rest.as_bytes();
        let marker_len = match bytes.first().copied() {
            Some(b'-' | b'*' | b'+') => 1,
            Some(b) if b.is_ascii_digit() => {
                let digits = bytes
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                if digits == 0 || digits > 9 {
                    0
                } else if matches!(bytes.get(digits), Some(b'.' | b')')) {
                    digits + 1
                } else {
                    0
                }
            }
            _ => 0,
        };
        if marker_len == 0 {
            *self = saved;
            return None;
        }
        let after = &self.rest[marker_len..];
        let valid_sep = after.is_empty() || matches!(after.as_bytes().first(), Some(b' ' | b'\t'));
        if !valid_sep {
            *self = saved;
            return None;
        }
        self.rest = after;
        self.col += marker_len;
        let post_spaces = self.peek_spaces();
        let content_pad = if self.is_blank() || post_spaces >= 5 {
            1
        } else {
            post_spaces
        };
        if content_pad > 0 {
            self.consume_cols(content_pad);
        }
        Some(indent + marker_len + content_pad)
    }
}

fn is_thematic_break(trimmed: &str) -> bool {
    let mut marker: Option<u8> = None;
    let mut count = 0usize;
    for b in trimmed.bytes() {
        match b {
            b' ' | b'\t' => {}
            b'-' | b'*' | b'_' => match marker {
                None => {
                    marker = Some(b);
                    count = 1;
                }
                Some(m) if m == b => count += 1,
                Some(_) => return false,
            },
            _ => return false,
        }
    }
    count >= 3
}

fn open_code_fence_detail(md: &str) -> Option<(char, usize, String)> {
    let mut containers: Vec<FenceContainer> = Vec::new();
    let mut open: Option<(char, usize, usize)> = None;

    for line in md.lines() {
        let mut cursor = LineCursor::new(line);
        let mut matched = 0usize;
        while matched < containers.len() {
            let ok = match containers[matched] {
                FenceContainer::Quote => cursor.try_quote(),
                FenceContainer::List(indent) => {
                    if cursor.is_blank() {
                        true
                    } else if cursor.peek_spaces() >= indent {
                        cursor.consume_cols(indent);
                        true
                    } else {
                        false
                    }
                }
            };
            if !ok {
                break;
            }
            matched += 1;
        }
        containers.truncate(matched);
        if open.is_some_and(|(_, _, depth)| depth > matched) {
            open = None;
        }

        if let Some((och, olen, _)) = open {
            if cursor.peek_spaces() <= 3 {
                cursor.consume_all_spaces();
                if let Some((ch, len)) = fence_marker(cursor.rest) {
                    if ch == och && len >= olen && cursor.rest[len..].trim().is_empty() {
                        open = None;
                    }
                }
            }
            continue;
        }

        loop {
            if cursor.try_quote() {
                containers.push(FenceContainer::Quote);
            } else if let Some(indent) = cursor.try_list_marker() {
                containers.push(FenceContainer::List(indent));
            } else {
                break;
            }
        }

        if cursor.peek_spaces() <= 3 {
            cursor.consume_all_spaces();
            if let Some((ch, len)) = fence_marker(cursor.rest) {
                let rest = &cursor.rest[len..];
                if ch != '`' || !rest.contains('`') {
                    open = Some((ch, len, containers.len()));
                }
            }
        }
    }

    let (ch, len, depth) = open?;
    let mut prefix = String::new();
    for c in &containers[..depth] {
        match *c {
            FenceContainer::Quote => prefix.push_str("> "),
            FenceContainer::List(indent) => {
                for _ in 0..indent {
                    prefix.push(' ');
                }
            }
        }
    }
    Some((ch, len, prefix))
}

pub(crate) fn open_code_fence(md: &str) -> Option<(char, usize)> {
    open_code_fence_detail(md).map(|(ch, len, _)| (ch, len))
}

pub(crate) fn open_code_fence_close_line(md: &str) -> Option<String> {
    let (ch, len, mut prefix) = open_code_fence_detail(md)?;
    for _ in 0..len {
        prefix.push(ch);
    }
    Some(prefix)
}

// --- Pure-Rust TeX -> Unicode math formatter (Cambria Math) ---

fn latex_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" | "varpi" => "π",
        "rho" | "varrho" => "ρ",
        "sigma" | "varsigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "propto" => "∝",
        "infty" => "∞",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "degree" => "°",
        "circ" => "∘",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "mathbb" => "",
        "left" | "right" | "big" | "Big" | "bigg" | "Bigg" => "",
        _ => return None,
    })
}

fn to_superscript_char(c: char) -> Option<char> {
    Some(match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        'x' => 'ˣ',
        'y' => 'ʸ',
        'a' => 'ᵃ',
        'b' => 'ᵇ',
        'c' => 'ᶜ',
        'd' => 'ᵈ',
        'e' => 'ᵉ',
        'k' => 'ᵏ',
        'm' => 'ᵐ',
        'p' => 'ᵖ',
        't' => 'ᵗ',
        _ => return None,
    })
}

fn to_subscript_char(c: char) -> Option<char> {
    Some(match c {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'h' => 'ₕ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'l' => 'ₗ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        _ => return None,
    })
}

fn read_braced_group(s: &str, pos: &mut usize) -> Option<String> {
    let bytes = s.as_bytes();
    while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return None;
    }
    if bytes[*pos] != b'{' {
        if bytes[*pos] == b'\\' {
            let start = *pos;
            *pos += 1;
            if *pos < bytes.len() {
                if bytes[*pos].is_ascii_alphabetic() {
                    while *pos < bytes.len() && bytes[*pos].is_ascii_alphabetic() {
                        *pos += 1;
                    }
                } else {
                    let ch = s[*pos..].chars().next()?;
                    *pos += ch.len_utf8();
                }
            }
            return Some(s[start..*pos].to_string());
        }
        let ch = s[*pos..].chars().next()?;
        *pos += ch.len_utf8();
        return Some(ch.to_string());
    }
    *pos += 1;
    let start = *pos;
    let mut depth = 1usize;
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b == b'\\' && *pos + 1 < bytes.len() {
            *pos += 2;
            continue;
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                let inner = s[start..*pos].to_string();
                *pos += 1;
                return Some(inner);
            }
        }
        *pos += 1;
    }
    Some(s[start..].to_string())
}

fn is_single_display_token(s: &str) -> bool {
    let mut chars = s.trim().chars();
    chars.next().is_some() && chars.next().is_none()
}

const MAX_LATEX_DEPTH: usize = 32;

pub fn split_simple_fraction(tex: &str) -> Option<(String, String)> {
    let trimmed = tex.trim();
    let rest = trimmed
        .strip_prefix(r"\frac")
        .or_else(|| trimmed.strip_prefix(r"\dfrac"))
        .or_else(|| trimmed.strip_prefix(r"\tfrac"))?;
    let mut pos = 0;
    let num = read_braced_group(rest, &mut pos)?;
    let den = read_braced_group(rest, &mut pos)?;
    if rest[pos..].trim().is_empty() {
        Some((
            format_latex_pretty_inner(&num, 1),
            format_latex_pretty_inner(&den, 1),
        ))
    } else {
        None
    }
}

pub fn format_latex_pretty(tex: &str) -> String {
    format_latex_pretty_inner(tex, 0)
}

fn format_latex_pretty_inner(tex: &str, depth: usize) -> String {
    if depth >= MAX_LATEX_DEPTH {
        return tex.to_string();
    }
    let mut out = String::with_capacity(tex.len());
    let bytes = tex.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                let next = bytes[i];
                if !next.is_ascii_alphabetic() {
                    match next {
                        b',' | b';' | b':' | b' ' | b'!' => out.push(' '),
                        b'\\' => out.push('\n'),
                        b'{' | b'}' | b'%' | b'#' | b'$' | b'_' | b'&' => {
                            out.push(next as char);
                        }
                        _ => {
                            let ch = tex[i..].chars().next().unwrap();
                            out.push(ch);
                            i += ch.len_utf8();
                            continue;
                        }
                    }
                    i += 1;
                    continue;
                }
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let cmd = &tex[start..i];
                match cmd {
                    "frac" | "dfrac" | "tfrac" => {
                        if let (Some(n), Some(d)) =
                            (read_braced_group(tex, &mut i), read_braced_group(tex, &mut i))
                        {
                            let pn = format_latex_pretty_inner(&n, depth + 1);
                            let pd = format_latex_pretty_inner(&d, depth + 1);
                            if is_single_display_token(&pn) && is_single_display_token(&pd) {
                                out.push_str(&pn);
                                out.push('/');
                                out.push_str(&pd);
                            } else {
                                out.push('(');
                                out.push_str(&pn);
                                out.push_str(")/(");
                                out.push_str(&pd);
                                out.push(')');
                            }
                        }
                    }
                    "sqrt" => {
                        // Optional root index like \sqrt[3]{x}
                        let mut root_idx = None;
                        if i < bytes.len() && bytes[i] == b'[' {
                            if let Some(end) = tex[i + 1..].find(']') {
                                root_idx = Some(format_latex_pretty_inner(
                                    &tex[i + 1..i + 1 + end],
                                    depth + 1,
                                ));
                                i += end + 2;
                            }
                        }
                        if let Some(rad) = read_braced_group(tex, &mut i) {
                            let pr = format_latex_pretty_inner(&rad, depth + 1);
                            if let Some(idx) = root_idx {
                                let mapped: Option<String> =
                                    idx.chars().map(to_superscript_char).collect();
                                if let Some(sup) = mapped {
                                    out.push_str(&sup);
                                } else {
                                    out.push_str(&idx);
                                }
                            }
                            out.push('√');
                            if is_single_display_token(&pr) {
                                out.push_str(&pr);
                            } else {
                                out.push('(');
                                out.push_str(&pr);
                                out.push(')');
                            }
                        } else {
                            out.push('√');
                        }
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "operatorname" | "mathcal"
                    | "mathsf" | "mathtt" | "boldsymbol" | "textbf" | "textit" => {
                        if let Some(inner) = read_braced_group(tex, &mut i) {
                            if matches!(cmd, "text" | "mathrm" | "operatorname" | "textbf") {
                                out.push_str(&inner);
                            } else {
                                out.push_str(&format_latex_pretty_inner(&inner, depth + 1));
                            }
                        }
                    }
                    "mathbb" => {
                        if let Some(inner) = read_braced_group(tex, &mut i) {
                            for ch in inner.chars() {
                                let mapped = match ch {
                                    'R' => 'ℝ',
                                    'N' => 'ℕ',
                                    'Z' => 'ℤ',
                                    'Q' => 'ℚ',
                                    'C' => 'ℂ',
                                    other => other,
                                };
                                out.push(mapped);
                            }
                        }
                    }
                    other => {
                        if let Some(sym) = latex_symbol(other) {
                            out.push_str(sym);
                        } else {
                            out.push('\\');
                            out.push_str(other);
                        }
                    }
                }
            }
            b'^' | b'_' => {
                let is_sup = bytes[i] == b'^';
                i += 1;
                if let Some(raw) = read_braced_group(tex, &mut i) {
                    let pretty = format_latex_pretty_inner(&raw, depth + 1);
                    let mapped: Option<String> = pretty
                        .chars()
                        .map(|c| {
                            if is_sup {
                                to_superscript_char(c)
                            } else {
                                to_subscript_char(c)
                            }
                        })
                        .collect();
                    if let Some(unicode) = mapped.filter(|s| !s.is_empty()) {
                        out.push_str(&unicode);
                    } else if is_single_display_token(&pretty) {
                        out.push(if is_sup { '^' } else { '_' });
                        out.push_str(&pretty);
                    } else {
                        out.push(if is_sup { '^' } else { '_' });
                        out.push('(');
                        out.push_str(&pretty);
                        out.push(')');
                    }
                }
            }
            b'{' | b'}' => {
                i += 1;
            }
            _ => {
                let ch = tex[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

// --- Incremental syntax highlighting producing styled CodeSpan lines ---

struct OpenBlockCache {
    block_idx: usize,
    token: String,
    stable_prefix: String,
    stable_lines: Vec<Vec<CodeSpan>>,
    parse_state: ParseState,
    highlight_state: HighlightState,
}

pub type HighlightedLines = Arc<[Vec<CodeSpan>]>;

#[derive(Default)]
pub struct HighlightCache {
    entries: HashMap<String, HashMap<String, HighlightedLines>>,
    open: Option<OpenBlockCache>,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    lines_highlighted: usize,
}

#[cfg(test)]
impl HighlightCache {
    pub fn hits(&self) -> usize {
        self.hits
    }

    pub fn cached_blocks(&self) -> usize {
        self.entries.values().map(HashMap::len).sum()
    }

    pub fn lines_highlighted(&self) -> usize {
        self.lines_highlighted
    }
}

fn resolve_syntax(token: &str) -> &'static SyntaxReference {
    let ss = syntax_set();
    let mapped = match token.to_ascii_lowercase().as_str() {
        "ts" | "tsx" | "jsx" => "js",
        "py" => "py",
        "rs" => "rs",
        "sh" | "bash" | "zsh" | "shell" => "sh",
        "yml" => "yaml",
        "ps1" | "powershell" => "ps1",
        _ => token,
    };

    ss.find_syntax_by_token(token)
        .or_else(|| ss.find_syntax_by_token(mapped))
        .unwrap_or_else(|| ss.find_syntax_plain_text())
}

fn style_to_rgba(fg: syntect::highlighting::Color) -> [f32; 4] {
    [
        fg.r as f32 / 255.0,
        fg.g as f32 / 255.0,
        fg.b as f32 / 255.0,
        1.0,
    ]
}

fn default_code_rgba() -> [f32; 4] {
    [0.886, 0.910, 0.941, 1.0]
}

fn highlight_lines_into(
    parse_state: &mut ParseState,
    highlight_state: &mut HighlightState,
    text: &str,
    out: &mut Vec<Vec<CodeSpan>>,
) -> usize {
    let ss = syntax_set();
    let highlighter = Highlighter::new(theme());
    let mut count = 0usize;
    for line in LinesWithEndings::from(text) {
        count += 1;
        let line_no_nl = line.trim_end_matches(['\r', '\n']);
        let mut spans = Vec::new();
        match parse_state.parse_line(line, ss) {
            Ok(ops) => {
                for (style, frag) in
                    HighlightIterator::new(highlight_state, &ops[..], line, &highlighter)
                {
                    let trimmed = frag.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        continue;
                    }
                    let color = style_to_rgba(style.foreground);
                    let bold = style
                        .font_style
                        .contains(syntect::highlighting::FontStyle::BOLD);
                    let italic = style
                        .font_style
                        .contains(syntect::highlighting::FontStyle::ITALIC);
                    spans.push(CodeSpan {
                        text: trimmed.to_string(),
                        color,
                        bold,
                        italic,
                    });
                }
            }
            Err(_) => {
                if !line_no_nl.is_empty() {
                    spans.push(CodeSpan {
                        text: line_no_nl.to_string(),
                        color: default_code_rgba(),
                        bold: false,
                        italic: false,
                    });
                }
            }
        }
        out.push(spans);
    }
    count
}

fn highlight_code_lines(
    lang: &str,
    code: &str,
    block_idx: usize,
    cache: Option<&mut HighlightCache>,
    cacheable: bool,
) -> Arc<[Vec<CodeSpan>]> {
    let token = lang.trim();
    if let Some(c) = cache {
        if let Some(cached) = c.entries.get(token).and_then(|m| m.get(code)) {
            #[cfg(test)]
            {
                c.hits += 1;
            }
            return Arc::clone(cached);
        }
        if cacheable {
            let lines = match c.open.take() {
                Some(mut open)
                    if open.block_idx == block_idx
                        && open.token == token
                        && code.starts_with(&open.stable_prefix) =>
                {
                    let delta = &code[open.stable_prefix.len()..];
                    let _lines = highlight_lines_into(
                        &mut open.parse_state,
                        &mut open.highlight_state,
                        delta,
                        &mut open.stable_lines,
                    );
                    #[cfg(test)]
                    {
                        c.lines_highlighted += _lines;
                    }
                    open.stable_lines
                }
                _ => {
                    let highlighter = Highlighter::new(theme());
                    let mut parse_state = ParseState::new(resolve_syntax(token));
                    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
                    let mut buf = Vec::new();
                    let _lines =
                        highlight_lines_into(&mut parse_state, &mut highlight_state, code, &mut buf);
                    #[cfg(test)]
                    {
                        c.lines_highlighted += _lines;
                    }
                    buf
                }
            };
            let shared: Arc<[Vec<CodeSpan>]> = Arc::from(lines);
            c.entries
                .entry(token.to_string())
                .or_default()
                .insert(code.to_string(), Arc::clone(&shared));
            return shared;
        }

        let stable_end = code.rfind('\n').map_or(0, |i| i + 1);
        let (stable, tail) = code.split_at(stable_end);
        let reusable = c.open.as_ref().is_some_and(|open| {
            open.block_idx == block_idx
                && open.token == token
                && stable.starts_with(&open.stable_prefix)
        });
        if !reusable {
            let highlighter = Highlighter::new(theme());
            let mut parse_state = ParseState::new(resolve_syntax(token));
            let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
            let mut stable_lines = Vec::new();
            let _lines = highlight_lines_into(
                &mut parse_state,
                &mut highlight_state,
                stable,
                &mut stable_lines,
            );
            #[cfg(test)]
            {
                c.lines_highlighted += _lines;
            }
            c.open = Some(OpenBlockCache {
                block_idx,
                token: token.to_string(),
                stable_prefix: stable.to_string(),
                stable_lines,
                parse_state,
                highlight_state,
            });
        } else if let Some(open) = c.open.as_mut() {
            if stable.len() > open.stable_prefix.len() {
                let delta = &stable[open.stable_prefix.len()..];
                let _lines = highlight_lines_into(
                    &mut open.parse_state,
                    &mut open.highlight_state,
                    delta,
                    &mut open.stable_lines,
                );
                #[cfg(test)]
                {
                    c.lines_highlighted += _lines;
                }
                open.stable_prefix.push_str(delta);
            }
        }

        let open = c.open.as_ref().unwrap();
        if tail.is_empty() {
            return Arc::from(open.stable_lines.as_slice());
        }
        let mut tail_parse = open.parse_state.clone();
        let mut tail_highlight = open.highlight_state.clone();
        let mut full = open.stable_lines.clone();
        let _lines = highlight_lines_into(&mut tail_parse, &mut tail_highlight, tail, &mut full);
        #[cfg(test)]
        {
            c.lines_highlighted += _lines;
        }
        return Arc::from(full);
    }

    let highlighter = Highlighter::new(theme());
    let mut parse_state = ParseState::new(resolve_syntax(token));
    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
    let mut lines = Vec::new();
    highlight_lines_into(&mut parse_state, &mut highlight_state, code, &mut lines);
    Arc::from(lines)
}

// --- pulldown-cmark -> MarkdownDoc AST ---

#[derive(Default)]
struct InlineStyle {
    bold: usize,
    italic: usize,
    strike: usize,
    link: Option<String>,
}

impl InlineStyle {
    fn push_run(&self, out: &mut Vec<InlineRun>, text: &str, code: bool, math: bool) {
        if text.is_empty() {
            return;
        }
        if !code && !math {
            if let Some(last) = out.last_mut() {
                if !last.code
                    && !last.math
                    && last.bold == (self.bold > 0)
                    && last.italic == (self.italic > 0)
                    && last.strike == (self.strike > 0)
                    && last.link == self.link
                {
                    last.text.push_str(text);
                    return;
                }
            }
        }
        out.push(InlineRun {
            text: text.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            math,
            link: self.link.clone(),
        });
    }
}

enum Container {
    Root(Vec<Block>),
    BlockQuote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    ListItem {
        checked: Option<bool>,
        blocks: Vec<Block>,
    },
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    Paragraph {
        runs: Vec<InlineRun>,
    },
    Table {
        alignments: Vec<TableAlign>,
        headers: Vec<Vec<InlineRun>>,
        rows: Vec<Vec<Vec<InlineRun>>>,
        cur_row: Vec<Vec<InlineRun>>,
        cur_cell: Option<Vec<InlineRun>>,
    },
}

fn active_runs(stack: &mut [Container]) -> Option<&mut Vec<InlineRun>> {
    for frame in stack.iter_mut().rev() {
        match frame {
            Container::Heading { runs, .. } | Container::Paragraph { runs } => return Some(runs),
            Container::Table {
                cur_cell: Some(cell),
                ..
            } => return Some(cell),
            Container::ListItem { blocks, .. } => {
                if !matches!(blocks.last(), Some(Block::Paragraph { .. })) {
                    blocks.push(Block::Paragraph { runs: Vec::new() });
                }
                if let Some(Block::Paragraph { runs }) = blocks.last_mut() {
                    return Some(runs);
                }
                return None;
            }
            _ => continue,
        }
    }
    None
}

fn push_block(stack: &mut [Container], block: Block) {
    for frame in stack.iter_mut().rev() {
        match frame {
            Container::Root(blocks)
            | Container::BlockQuote(blocks)
            | Container::ListItem { blocks, .. } => {
                blocks.push(block);
                return;
            }
            _ => continue,
        }
    }
}

pub fn parse_markdown(input: &str) -> MarkdownDoc {
    parse_markdown_impl(input, None)
}

pub fn parse_markdown_with_cache(input: &str, cache: &mut HighlightCache) -> MarkdownDoc {
    parse_markdown_impl(input, Some(cache))
}

fn parse_markdown_impl(input: &str, mut cache: Option<&mut HighlightCache>) -> MarkdownDoc {
    let normalized = normalize_latex_delimiters(input);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH;
    let has_unclosed_tail = cache.is_some()
        && (normalized.contains("```") || normalized.contains("~~~"))
        && open_code_fence(&normalized).is_some();

    let mut parser = Parser::new_ext(&normalized, options);
    let mut pending: VecDeque<Event<'_>> = VecDeque::new();
    let mut stack: Vec<Container> = vec![Container::Root(Vec::new())];
    let mut style = InlineStyle::default();
    let mut in_code_block = false;
    let mut code_is_fenced = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();
    let mut code_block_idx: usize = 0;

    while let Some(ev) = pending.pop_front().or_else(|| parser.next()) {
        if in_code_block {
            match ev {
                Event::Text(t) | Event::Code(t) => code_buf.push_str(&t),
                Event::SoftBreak | Event::HardBreak => code_buf.push('\n'),
                Event::End(TagEnd::CodeBlock) => {
                    in_code_block = false;
                    code_block_idx += 1;
                    let is_trailing_unclosed = if has_unclosed_tail && code_is_fenced {
                        loop {
                            match parser.next() {
                                Some(
                                    next_ev @ Event::End(
                                        TagEnd::BlockQuote(_) | TagEnd::Item | TagEnd::List(_),
                                    ),
                                ) => pending.push_back(next_ev),
                                Some(other) => {
                                    pending.push_back(other);
                                    break false;
                                }
                                None => break true,
                            }
                        }
                    } else {
                        false
                    };
                    code_is_fenced = false;
                    let cacheable = !is_trailing_unclosed;
                    let lines = highlight_code_lines(
                        &code_lang,
                        &code_buf,
                        code_block_idx,
                        cache.as_deref_mut(),
                        cacheable,
                    );
                    push_block(
                        &mut stack,
                        Block::CodeBlock {
                            idx: code_block_idx,
                            lang: code_lang.trim().to_string(),
                            raw: code_buf.trim_end_matches('\n').to_string(),
                            lines,
                        },
                    );
                    code_lang.clear();
                    code_buf.clear();
                }
                _ => {}
            }
            continue;
        }

        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                stack.push(Container::Heading {
                    level: level as u8,
                    runs: Vec::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(Container::Heading { level, runs }) = stack.pop() {
                    push_block(&mut stack, Block::Heading { level, runs });
                }
            }
            Event::Start(Tag::Paragraph) => {
                stack.push(Container::Paragraph { runs: Vec::new() });
            }
            Event::End(TagEnd::Paragraph) => {
                if let Some(Container::Paragraph { runs }) = stack.pop() {
                    if !runs.is_empty() {
                        push_block(&mut stack, Block::Paragraph { runs });
                    }
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                stack.push(Container::BlockQuote(Vec::new()));
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if let Some(Container::BlockQuote(blocks)) = stack.pop() {
                    push_block(&mut stack, Block::BlockQuote { blocks });
                }
            }
            Event::Start(Tag::List(start)) => {
                stack.push(Container::List {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    items: Vec::new(),
                });
            }
            Event::End(TagEnd::List(_)) => {
                if let Some(Container::List {
                    ordered,
                    start,
                    items,
                }) = stack.pop()
                {
                    push_block(
                        &mut stack,
                        Block::List {
                            ordered,
                            start,
                            items,
                        },
                    );
                }
            }
            Event::Start(Tag::Item) => {
                stack.push(Container::ListItem {
                    checked: None,
                    blocks: Vec::new(),
                });
            }
            Event::End(TagEnd::Item) => {
                if let Some(Container::ListItem { checked, blocks }) = stack.pop() {
                    if let Some(Container::List { items, .. }) = stack.last_mut() {
                        items.push(ListItem { checked, blocks });
                    }
                }
            }
            Event::TaskListMarker(checked) => {
                for frame in stack.iter_mut().rev() {
                    if let Container::ListItem { checked: slot, .. } = frame {
                        *slot = Some(checked);
                        break;
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_is_fenced = matches!(kind, CodeBlockKind::Fenced(_));
                code_buf.clear();
                code_lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Event::Start(Tag::Table(aligns)) => {
                let alignments = aligns
                    .into_iter()
                    .map(|a| match a {
                        Alignment::Left => TableAlign::Left,
                        Alignment::Center => TableAlign::Center,
                        Alignment::Right => TableAlign::Right,
                        Alignment::None => TableAlign::None,
                    })
                    .collect();
                stack.push(Container::Table {
                    alignments,
                    headers: Vec::new(),
                    rows: Vec::new(),
                    cur_row: Vec::new(),
                    cur_cell: None,
                });
            }
            Event::End(TagEnd::Table) => {
                if let Some(Container::Table {
                    alignments,
                    headers,
                    rows,
                    ..
                }) = stack.pop()
                {
                    push_block(
                        &mut stack,
                        Block::Table {
                            alignments,
                            headers,
                            rows,
                        },
                    );
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(Container::Table { cur_row, .. }) = stack.last_mut() {
                    cur_row.clear();
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(Container::Table {
                    headers, cur_row, ..
                }) = stack.last_mut()
                {
                    *headers = std::mem::take(cur_row);
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(Container::Table { cur_row, .. }) = stack.last_mut() {
                    cur_row.clear();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(Container::Table { rows, cur_row, .. }) = stack.last_mut() {
                    rows.push(std::mem::take(cur_row));
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(Container::Table { cur_cell, .. }) = stack.last_mut() {
                    *cur_cell = Some(Vec::new());
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(Container::Table {
                    cur_row, cur_cell, ..
                }) = stack.last_mut()
                {
                    cur_row.push(cur_cell.take().unwrap_or_default());
                }
            }
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                style.link = is_safe_url(&dest_url).then(|| dest_url.to_string());
            }
            Event::End(TagEnd::Link) => style.link = None,
            Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => {
                if let Some(runs) = active_runs(&mut stack) {
                    style.push_run(runs, &s, false, false);
                }
            }
            Event::Code(s) => {
                if let Some(runs) = active_runs(&mut stack) {
                    style.push_run(runs, &s, true, false);
                }
            }
            Event::InlineMath(tex) => {
                let pretty = format_latex_pretty(&tex);
                if let Some(runs) = active_runs(&mut stack) {
                    style.push_run(runs, &pretty, false, true);
                }
            }
            Event::DisplayMath(tex) => {
                let raw = tex.trim().to_string();
                let pretty = format_latex_pretty(&raw);
                push_block(&mut stack, Block::DisplayMath { raw, pretty });
            }
            Event::SoftBreak => {
                if let Some(runs) = active_runs(&mut stack) {
                    style.push_run(runs, "\n", false, false);
                }
            }
            Event::HardBreak => {
                if let Some(runs) = active_runs(&mut stack) {
                    style.push_run(runs, "\n", false, false);
                }
            }
            Event::Rule => push_block(&mut stack, Block::ThematicBreak),
            _ => {}
        }
    }

    if in_code_block {
        code_block_idx += 1;
        let lines = highlight_code_lines(&code_lang, &code_buf, code_block_idx, cache, false);
        push_block(
            &mut stack,
            Block::CodeBlock {
                idx: code_block_idx,
                lang: code_lang.trim().to_string(),
                raw: code_buf.trim_end_matches('\n').to_string(),
                lines,
            },
        );
    }

    // Close any unclosed containers cleanly (e.g., streaming mid-paragraph or mid-list).
    while stack.len() > 1 {
        match stack.pop() {
            Some(Container::Heading { level, runs }) => {
                push_block(&mut stack, Block::Heading { level, runs });
            }
            Some(Container::Paragraph { runs }) if !runs.is_empty() => {
                push_block(&mut stack, Block::Paragraph { runs });
            }
            Some(Container::BlockQuote(blocks)) => {
                push_block(&mut stack, Block::BlockQuote { blocks });
            }
            Some(Container::ListItem { checked, blocks }) => {
                if let Some(Container::List { items, .. }) = stack.last_mut() {
                    items.push(ListItem { checked, blocks });
                }
            }
            Some(Container::List {
                ordered,
                start,
                items,
            }) => {
                push_block(
                    &mut stack,
                    Block::List {
                        ordered,
                        start,
                        items,
                    },
                );
            }
            Some(Container::Table {
                alignments,
                headers,
                rows,
                ..
            }) => {
                push_block(
                    &mut stack,
                    Block::Table {
                        alignments,
                        headers,
                        rows,
                    },
                );
            }
            _ => {}
        }
    }

    let blocks = match stack.pop() {
        Some(Container::Root(b)) => b,
        _ => Vec::new(),
    };
    MarkdownDoc { blocks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_html_is_kept_as_literal_text_and_unsafe_links_stripped() {
        let md = r#"Hello <script>alert(1)</script> [bad](javascript:alert(1)) [ok](https://example.com)"#;
        let doc = parse_markdown(md);
        let Block::Paragraph { runs } = &doc.blocks[0] else {
            panic!("expected paragraph");
        };
        let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert!(joined.contains("<script>alert(1)</script>"));
        assert!(joined.contains("bad"));
        assert!(runs.iter().filter(|r| r.text.contains("bad")).all(|r| r.link.is_none()));
        assert!(runs.iter().all(|r| r.link.as_deref().is_none_or(|u| !u.contains("javascript:"))));
        assert_eq!(
            runs.iter().find(|r| r.text == "ok").unwrap().link.as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn preserves_math_pretty_formatting_and_ignores_code_delimiters() {
        let md = "Inline $a_1 + b^2$ and \\(x_1\\)\n\n\\[\\frac{\\alpha}{\\beta}\\]\n\n`\\(literal\\)`\n\n```tex\n\\[kept\\]\n```";
        let normalized = normalize_latex_delimiters(md);
        assert!(normalized.contains(r#"\[kept\]"#));

        let doc = parse_markdown(md);
        let Block::Paragraph { runs } = &doc.blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(runs.iter().any(|r| r.math && r.text.contains("a₁ + b²")));
        assert!(runs.iter().any(|r| r.math && r.text == "x₁"));

        let Some(Block::DisplayMath { raw, pretty }) = doc.blocks.get(1) else {
            panic!("expected display math block");
        };
        assert_eq!(raw, r"\frac{\alpha}{\beta}");
        assert_eq!(pretty, "α/β");

        let Block::Paragraph { runs: code_runs } = &doc.blocks[2] else {
            panic!("expected inline code paragraph");
        };
        assert!(code_runs.iter().any(|r| r.code && r.text == r"\(literal\)"));
    }

    #[test]
    fn format_latex_pretty_handles_roots_greek_and_operators() {
        assert_eq!(format_latex_pretty(r"\sqrt{x^2 + y^2}"), "√(x² + y²)");
        assert_eq!(format_latex_pretty(r"a \leq b \Rightarrow c \neq 0"), "a ≤ b ⇒ c ≠ 0");
        assert_eq!(
            split_simple_fraction(r"\frac{a + b}{c}"),
            Some(("a + b".into(), "c".into()))
        );
        assert_eq!(split_simple_fraction(r"\frac{a}{b} + 1"), None);
    }

    #[test]
    fn format_latex_pretty_handles_unbraced_control_sequences() {
        assert_eq!(format_latex_pretty(r"x^\alpha"), "x^α");
        assert_eq!(format_latex_pretty(r"x_\beta"), "x_β");
        assert_eq!(format_latex_pretty(r"x^\alpha_2"), "x^α₂");
        assert_eq!(format_latex_pretty(r"\frac\alpha\beta"), "α/β");
        assert_eq!(format_latex_pretty(r"\frac\alpha{b}"), "α/b");
        assert_eq!(format_latex_pretty(r"\frac{a}\beta"), "a/β");
        assert_eq!(
            split_simple_fraction(r"\frac\alpha\beta"),
            Some(("α".into(), "β".into()))
        );
        assert_eq!(format_latex_pretty(r"\sqrt\pi"), "√π");
        assert_eq!(format_latex_pretty(r"x^\{"), "x^{");
        assert_eq!(format_latex_pretty(r"x^\}"), "x^}");
        assert_eq!(format_latex_pretty(r"x^\%"), "x^%");
        assert_eq!(format_latex_pretty(r"x^\unknown"), r"x^(\unknown)");
        assert_eq!(format_latex_pretty("x^\\α"), "x^α");
        assert_eq!(format_latex_pretty(r"x^\"), "x^()");

        let mut nested_unbraced = r"\alpha".to_string();
        for _ in 0..40 {
            nested_unbraced = format!(r"\frac{{{nested_unbraced}}}{{\alpha}}");
        }
        assert!(format_latex_pretty(&nested_unbraced).contains(r"\alpha"));
        let (num, den) =
            split_simple_fraction(&nested_unbraced).expect("expected outer fraction");
        assert_eq!(den, "α");
        assert!(num.contains(r"\alpha"));
    }

    #[test]
    fn format_latex_pretty_caps_recursion_depth() {
        let mut nested_sqrt = r"\alpha".to_string();
        for _ in 0..40 {
            nested_sqrt = format!(r"\sqrt{{{nested_sqrt}}}");
        }
        let sqrt_out = format_latex_pretty(&nested_sqrt);
        assert!(
            sqrt_out.contains(r"\alpha"),
            "expected recursion cap to leave inner \\alpha verbatim, got: {sqrt_out}"
        );

        let mut nested_frac = r"\alpha".to_string();
        for _ in 0..40 {
            nested_frac = format!(r"\frac{{{nested_frac}}}{{1}}");
        }
        let (num, den) = split_simple_fraction(&nested_frac).expect("expected outer fraction");
        assert_eq!(den, "1");
        assert!(
            num.contains(r"\alpha"),
            "expected split_simple_fraction to leave inner \\alpha verbatim, got: {num}"
        );

        let mut deep_frac = r"\alpha".to_string();
        let mut deep_sqrt = r"\alpha".to_string();
        let mut deep_sup = r"\alpha".to_string();
        let mut deep_style = r"\alpha".to_string();
        for _ in 0..250 {
            deep_frac = format!(r"\frac{{{deep_frac}}}{{1}}");
            deep_sqrt = format!(r"\sqrt{{{deep_sqrt}}}");
            deep_sup = format!("x^{{{deep_sup}}}");
            deep_style = format!(r"\mathit{{{deep_style}}}");
        }
        assert!(format_latex_pretty(&deep_frac).contains(r"\alpha"));
        assert!(split_simple_fraction(&deep_frac).unwrap().0.contains(r"\alpha"));
        assert!(format_latex_pretty(&deep_sqrt).contains(r"\alpha"));
        assert!(format_latex_pretty(&deep_sup).contains(r"\alpha"));
        assert!(format_latex_pretty(&deep_style).contains(r"\alpha"));
        assert_eq!(format_latex_pretty(r"\sqrt[3]{x^2}"), "³√(x²)");
    }

    #[test]
    fn parses_code_block_table_list_and_blockquote() {
        let md = "# Title\n\n> note\n\n- [x] done\n- [ ] todo\n\n```rust\nfn main() { let x = 42; }\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n";
        let doc = parse_markdown(md);
        assert!(matches!(doc.blocks[0], Block::Heading { level: 1, .. }));
        assert!(matches!(doc.blocks[1], Block::BlockQuote { .. }));
        let Block::List { items, .. } = &doc.blocks[2] else {
            panic!("expected list");
        };
        assert_eq!(items[0].checked, Some(true));
        assert_eq!(items[1].checked, Some(false));

        let Block::CodeBlock { lang, lines, idx, .. } = &doc.blocks[3] else {
            panic!("expected code block");
        };
        assert_eq!(lang, "rust");
        assert_eq!(*idx, 1);
        assert!(!lines.is_empty() && !lines[0].is_empty());

        let Block::Table { headers, rows, .. } = &doc.blocks[4] else {
            panic!("expected table");
        };
        assert_eq!(headers.len(), 2);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn normalize_latex_borrows_plain_markdown() {
        assert!(matches!(
            normalize_latex_delimiters("plain **markdown** $x$"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn normalize_latex_resets_unclosed_backtick_at_paragraph_break() {
        let md = "unclosed `tick \\(a\\)\nstill same para \\(a2\\)\n\nNext \\(b\\) and \\[c\\]\n   \r\n```text\n\\(d\\)\n```\n\nAfter \\(e\\)";
        assert_eq!(
            normalize_latex_delimiters(md),
            "unclosed `tick \\(a\\)\nstill same para \\(a2\\)\n\nNext $b$ and $$c$$\n   \r\n```text\n\\(d\\)\n```\n\nAfter $e$"
        );
    }

    #[test]
    fn highlight_cache_reuses_closed_blocks_identically() {
        let mut cache = HighlightCache::default();
        let tick1 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1";
        let tick2 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1\ny = 2";
        let tick3 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1\ny = 2\n```\n\n```rust\nlet a = 1;\n```";

        assert_eq!(parse_markdown_with_cache(tick1, &mut cache), parse_markdown(tick1));
        assert_eq!(cache.hits(), 0);
        assert_eq!(cache.cached_blocks(), 1);

        assert_eq!(parse_markdown_with_cache(tick2, &mut cache), parse_markdown(tick2));
        assert_eq!(cache.hits(), 1);

        assert_eq!(parse_markdown_with_cache(tick3, &mut cache), parse_markdown(tick3));
        assert_eq!(cache.hits(), 3);
        assert_eq!(cache.cached_blocks(), 2);
    }

    #[test]
    fn highlight_cache_streams_open_block_linearly() {
        let mut lines: Vec<String> = Vec::with_capacity(100);
        lines.push("pub fn sample(n: usize) -> usize {".into());
        lines.push("    /* multi-line".into());
        lines.push("       block comment".into());
        lines.push("       spanning lines */".into());
        for i in 0..95 {
            lines.push(format!("    let v{i} = {i}usize + \"str_{i}\".len();"));
        }
        lines.push("    v0".into());

        let mut cache = HighlightCache::default();
        for end in (2..=lines.len()).step_by(2) {
            let mut body = lines[..end].join("\n");
            if end % 4 == 0 {
                body.push_str("\n    let part");
            } else {
                body.push('\n');
            }
            let md = format!("```rust\n{body}");
            assert_eq!(
                parse_markdown_with_cache(&md, &mut cache),
                parse_markdown(&md),
                "mismatch on tick end={end}"
            );
        }
        let closed = format!("```rust\n{}\n```\n", lines.join("\n"));
        assert_eq!(
            parse_markdown_with_cache(&closed, &mut cache),
            parse_markdown(&closed)
        );
        assert!(
            cache.lines_highlighted() <= 160,
            "expected linear line highlighting (<=160), got {}",
            cache.lines_highlighted()
        );
    }

    #[test]
    fn base16_ocean_dark_theme_highlights_tokens_and_cache_shares_arc() {
        let near = |got: [f32; 4], rgb: [u8; 3]| {
            (got[0] - rgb[0] as f32 / 255.0).abs() < 0.01
                && (got[1] - rgb[1] as f32 / 255.0).abs() < 0.01
                && (got[2] - rgb[2] as f32 / 255.0).abs() < 0.01
        };
        let md = "```rust\n// note\nfn demo() { let s = \"hi\"; let n = 42; }\n```\n";
        let doc = parse_markdown(md);
        let Block::CodeBlock { lines, .. } = &doc.blocks[0] else {
            panic!("expected code block");
        };
        let find_span = |needle: &str| {
            lines
                .iter()
                .flatten()
                .find(|s| s.text == needle)
                .unwrap_or_else(|| panic!("missing span {needle:?} in {lines:?}"))
        };
        assert!(near(find_span("//").color, [0x65, 0x73, 0x7E]));
        assert!(near(find_span(" note").color, [0x65, 0x73, 0x7E]));
        assert!(near(find_span("let").color, [0xB4, 0x8E, 0xAD]));
        assert!(near(find_span("demo").color, [0x8F, 0xA1, 0xB3]));
        assert!(near(find_span("hi").color, [0xA3, 0xBE, 0x8C]));
        assert!(near(find_span("42").color, [0xD0, 0x87, 0x70]));

        let md_style = "```markdown\n**bold** *ital*\n```\n";
        let doc_style = parse_markdown(md_style);
        let Block::CodeBlock { lines: mlines, .. } = &doc_style.blocks[0] else {
            panic!("expected markdown code block");
        };
        let flat: Vec<_> = mlines.iter().flatten().collect();
        assert!(flat.iter().any(|s| s.text.contains("bold") && s.bold));
        assert!(flat.iter().any(|s| s.text.contains("ital") && s.italic));

        let mut cache = HighlightCache::default();
        let d1 = parse_markdown_with_cache(md, &mut cache);
        let d2 = parse_markdown_with_cache(md, &mut cache);
        let (Block::CodeBlock { lines: l1, .. }, Block::CodeBlock { lines: l2, .. }) =
            (&d1.blocks[0], &d2.blocks[0])
        else {
            panic!("expected code blocks");
        };
        assert!(Arc::ptr_eq(l1, l2));
    }

    #[test]
    fn open_code_fence_handles_blockquotes_and_lists() {
        // Blockquotes.
        assert_eq!(open_code_fence("> ```rust\n> let x = 1;"), Some(('`', 3)));
        assert_eq!(open_code_fence("> ```rust\n> let x = 1;\n> ```"), None);
        assert_eq!(open_code_fence("> ```rust\n> let x = 1;\n\noutside"), None);

        // Nested blockquotes.
        assert_eq!(open_code_fence(">> ~~~py\n>> x = 1"), Some(('~', 3)));
        assert_eq!(open_code_fence(">> ~~~py\n>> x = 1\n>> ~~~"), None);
        assert_eq!(open_code_fence(">> ~~~py\n>> x = 1\n> outer"), None);

        // Bullet lists.
        assert_eq!(open_code_fence("- ```python\n  x = 1"), Some(('`', 3)));
        assert_eq!(open_code_fence("- ```python\n  x = 1\n  ```"), None);
        assert_eq!(open_code_fence("- intro:\n\n  ```python\n  x = 1"), Some(('`', 3)));
        assert_eq!(open_code_fence("- ```python\n  x = 1\n\noutside"), None);
        assert_eq!(open_code_fence("- ```python\n  x = 1\n- next"), None);

        // Ordered lists.
        assert_eq!(open_code_fence("1. ```rust\n   let x = 1;"), Some(('`', 3)));
        assert_eq!(open_code_fence("1. ```rust\n   let x = 1;\n   ```"), None);
        assert_eq!(open_code_fence("10. intro\n    ```rust\n    let x = 1;"), Some(('`', 3)));
        assert_eq!(
            open_code_fence("10. intro\n    ```rust\n    let x = 1;\n    ```"),
            None
        );

        // Combined blockquote + list.
        assert_eq!(open_code_fence("> - ```rust\n>   let x = 1;"), Some(('`', 3)));
        assert_eq!(open_code_fence("> - ```rust\n>   let x = 1;\n>   ```"), None);

        // Indented code blocks and thematic breaks are not fences.
        assert_eq!(open_code_fence("    ```rust\n    x"), None);
        assert_eq!(open_code_fence("-     ```rust\n  x"), None);
        assert_eq!(open_code_fence("* * *\n    ```rust\n    x"), None);
    }

    #[test]
    fn highlight_cache_streams_nested_open_blocks_without_entry_bloat() {
        // Unclosed blockquote-nested Rust block.
        let mut lines: Vec<String> = Vec::with_capacity(40);
        lines.push("pub fn nested_demo() -> usize {".into());
        for i in 0..38 {
            lines.push(format!("    let v{i} = {i}usize;"));
        }
        lines.push("    v0".into());

        let mut cache = HighlightCache::default();
        for end in (2..=lines.len()).step_by(2) {
            let body = lines[..end]
                .iter()
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n");
            let md = format!("> ```rust\n{body}");
            assert_eq!(
                parse_markdown_with_cache(&md, &mut cache),
                parse_markdown(&md),
                "blockquote mismatch on end={end}"
            );
            assert_eq!(
                cache.cached_blocks(),
                0,
                "expected no partial cache entries while streaming blockquote fence (end={end})"
            );
        }
        assert!(
            cache.lines_highlighted() <= 60,
            "expected linear line highlighting (<=60), got {}",
            cache.lines_highlighted()
        );
        let closed = format!(
            "> ```rust\n{}\n> ```",
            lines
                .iter()
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert_eq!(
            parse_markdown_with_cache(&closed, &mut cache),
            parse_markdown(&closed)
        );
        assert_eq!(cache.cached_blocks(), 1);

        // Two-item list: item 1 closed Rust block, item 2 growing unclosed Python block.
        let mut list_cache = HighlightCache::default();
        let item1 = "- ```rust\n  let a = 1;\n  ```";
        for end in 1..=10usize {
            let py_lines = (0..end)
                .map(|i| format!("  x_{i} = {i}"))
                .collect::<Vec<_>>()
                .join("\n");
            let md = format!("{item1}\n- ```python\n{py_lines}");
            assert_eq!(
                parse_markdown_with_cache(&md, &mut list_cache),
                parse_markdown(&md),
                "list mismatch on end={end}"
            );
            assert_eq!(
                list_cache.cached_blocks(),
                1,
                "expected only item 1 cached while streaming item 2 (end={end})"
            );
        }
        assert!(list_cache.hits() > 0, "expected item 1 cache reuse");
        assert!(
            list_cache.lines_highlighted() <= 25,
            "expected linear line highlighting (<=25), got {}",
            list_cache.lines_highlighted()
        );
        let py_closed = (0..10)
            .map(|i| format!("  x_{i} = {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let list_closed = format!("{item1}\n- ```python\n{py_closed}\n  ```");
        assert_eq!(
            parse_markdown_with_cache(&list_closed, &mut list_cache),
            parse_markdown(&list_closed)
        );
        assert_eq!(list_cache.cached_blocks(), 2);
    }
}
