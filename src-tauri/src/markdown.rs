use pulldown_cmark::html::push_html;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;
use syntect::highlighting::{HighlightIterator, HighlightState, Highlighter, Theme, ThemeSet};
use syntect::html::{append_highlighted_html_for_styled_line, IncludeBackground};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME: OnceLock<Theme> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    THEME.get_or_init(|| {
        let mut defaults = ThemeSet::load_defaults();
        defaults
            .themes
            .remove("base16-ocean.dark")
            .unwrap_or_default()
    })
}

pub fn warm_up() {
    let _ = syntax_set();
    let _ = theme();
}

pub fn push_escaped_html(out: &mut String, input: &str) {
    let bytes = input.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        last = i + 1;
    }
    if last < input.len() {
        out.push_str(&input[last..]);
    }
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_escaped_html(&mut out, input);
    out
}

fn is_safe_url(url: &str) -> bool {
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

pub(crate) fn open_code_fence(md: &str) -> Option<(char, usize)> {
    let mut open: Option<(char, usize)> = None;
    for line in md.lines() {
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            continue;
        }
        let Some((ch, len)) = fence_marker(trimmed) else {
            continue;
        };
        let rest = &trimmed[len..];
        match open {
            Some((och, olen)) if ch == och && len >= olen && rest.trim().is_empty() => {
                open = None;
            }
            None if ch != '`' || !rest.contains('`') => {
                open = Some((ch, len));
            }
            _ => {}
        }
    }
    open
}

struct OpenBlockCache {
    block_idx: usize,
    token: String,
    stable_prefix: String,
    stable_html: String,
    parse_state: ParseState,
    highlight_state: HighlightState,
}

#[derive(Default)]
pub struct HighlightCache {
    entries: HashMap<String, HashMap<String, String>>,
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

fn highlight_lines_into(
    parse_state: &mut ParseState,
    highlight_state: &mut HighlightState,
    text: &str,
    out: &mut String,
) -> usize {
    let ss = syntax_set();
    let highlighter = Highlighter::new(theme());
    let mut ranges = Vec::new();
    let mut count = 0usize;
    for line in LinesWithEndings::from(text) {
        count += 1;
        match parse_state.parse_line(line, ss) {
            Ok(ops) => {
                ranges.clear();
                ranges.extend(HighlightIterator::new(highlight_state, &ops[..], line, &highlighter));
                let before = out.len();
                if append_highlighted_html_for_styled_line(&ranges[..], IncludeBackground::No, out)
                    .is_err()
                {
                    out.truncate(before);
                    push_escaped_html(out, line);
                }
            }
            Err(_) => push_escaped_html(out, line),
        }
    }
    count
}

fn highlight_code_inner(token: &str, code: &str) -> String {
    let highlighter = Highlighter::new(theme());
    let mut parse_state = ParseState::new(resolve_syntax(token));
    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
    let mut highlighted = String::with_capacity(code.len() * 2);
    highlight_lines_into(&mut parse_state, &mut highlight_state, code, &mut highlighted);
    highlighted
}

fn wrap_code_block(token: &str, block_idx: usize, highlighted: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(highlighted.len() + 260);
    out.push_str(r#"<div class="code-block"><div class="code-header"><span class="code-lang">"#);
    if token.is_empty() {
        out.push_str("text");
    } else {
        push_escaped_html(&mut out, token);
    }
    out.push_str(r#"</span><div class="code-actions"><button type="button" class="copy-btn" command="--copy" commandfor="code-"#);
    let _ = write!(out, "{block_idx}");
    out.push_str(r#"" aria-label="Copy "#);
    if !token.is_empty() {
        push_escaped_html(&mut out, token);
        out.push(' ');
    }
    let _ = write!(
        out,
        r#"code block {block_idx}">Copy</button></div></div><pre class="overlay-scroll" tabindex="0" role="region" aria-label=""#
    );
    if token.is_empty() {
        let _ = write!(out, "Code block {block_idx}");
    } else {
        push_escaped_html(&mut out, token);
        let _ = write!(out, " code block {block_idx}");
    }
    let _ = write!(out, r#""><code id="code-{block_idx}">"#);
    out.push_str(highlighted);
    out.push_str("</code></pre></div>");
    out
}

fn inject_th_scope_col(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(idx) = rest.find("<th") {
        let after_idx = idx + 3;
        out.push_str(&rest[..after_idx]);
        let tail = &rest[after_idx..];
        if tail.starts_with('>') || tail.starts_with(r#" style=""#) {
            out.push_str(r#" scope="col""#);
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn highlight_code_block(
    lang: &str,
    code: &str,
    block_idx: usize,
    cache: Option<&mut HighlightCache>,
    cacheable: bool,
) -> String {
    let token = lang.trim();
    if let Some(c) = cache {
        if let Some(cached) = c.entries.get(token).and_then(|m| m.get(code)) {
            #[cfg(test)]
            {
                c.hits += 1;
            }
            return wrap_code_block(token, block_idx, cached);
        }
        if cacheable {
            let highlighted = match c.open.take() {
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
                        &mut open.stable_html,
                    );
                    #[cfg(test)]
                    {
                        c.lines_highlighted += _lines;
                    }
                    open.stable_html
                }
                _ => {
                    let highlighter = Highlighter::new(theme());
                    let mut parse_state = ParseState::new(resolve_syntax(token));
                    let mut highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
                    let mut buf = String::with_capacity(code.len() * 2);
                    let _lines =
                        highlight_lines_into(&mut parse_state, &mut highlight_state, code, &mut buf);
                    #[cfg(test)]
                    {
                        c.lines_highlighted += _lines;
                    }
                    buf
                }
            };
            let out = wrap_code_block(token, block_idx, &highlighted);
            c.entries
                .entry(token.to_string())
                .or_default()
                .insert(code.to_string(), highlighted);
            return out;
        }

        // Only cache complete lines ending in '\n' so syntect never retains state for a partial line.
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
            let mut stable_html = String::with_capacity(code.len() * 2);
            let _lines = highlight_lines_into(
                &mut parse_state,
                &mut highlight_state,
                stable,
                &mut stable_html,
            );
            #[cfg(test)]
            {
                c.lines_highlighted += _lines;
            }
            c.open = Some(OpenBlockCache {
                block_idx,
                token: token.to_string(),
                stable_prefix: stable.to_string(),
                stable_html,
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
                    &mut open.stable_html,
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
            return wrap_code_block(token, block_idx, &open.stable_html);
        }
        let mut tail_parse = open.parse_state.clone();
        let mut tail_highlight = open.highlight_state.clone();
        let mut full_html = String::with_capacity(open.stable_html.len() + tail.len() * 2);
        full_html.push_str(&open.stable_html);
        let _lines = highlight_lines_into(&mut tail_parse, &mut tail_highlight, tail, &mut full_html);
        #[cfg(test)]
        {
            c.lines_highlighted += _lines;
        }
        return wrap_code_block(token, block_idx, &full_html);
    }

    let highlighted = highlight_code_inner(token, code);
    wrap_code_block(token, block_idx, &highlighted)
}

#[cfg(test)]
pub fn render_markdown_to_html(input: &str) -> String {
    render_markdown_impl(input, None)
}

pub fn render_markdown_to_html_with_cache(input: &str, cache: &mut HighlightCache) -> String {
    render_markdown_impl(input, Some(cache))
}

fn render_markdown_impl(input: &str, mut cache: Option<&mut HighlightCache>) -> String {
    let normalized = normalize_latex_delimiters(input);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH;
    let has_unclosed_tail = cache.is_some()
        && (normalized.contains("```") || normalized.contains("~~~"))
        && open_code_fence(&normalized).is_some();
    let mut parser = Parser::new_ext(&normalized, options).peekable();

    let mut events = Vec::with_capacity(64);
    let mut in_code_block = false;
    let mut has_table = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();
    let mut code_block_idx: usize = 0;

    while let Some(ev) = parser.next() {
        if in_code_block {
            match ev {
                Event::Text(t) => code_buf.push_str(&t),
                Event::Code(t) => code_buf.push_str(&t),
                Event::SoftBreak | Event::HardBreak => code_buf.push('\n'),
                Event::End(TagEnd::CodeBlock) => {
                    in_code_block = false;
                    code_block_idx += 1;
                    let cacheable = !(parser.peek().is_none() && has_unclosed_tail);
                    events.push(Event::Html(
                        highlight_code_block(
                            &code_lang,
                            &code_buf,
                            code_block_idx,
                            cache.as_deref_mut(),
                            cacheable,
                        )
                        .into(),
                    ));
                    code_lang.clear();
                    code_buf.clear();
                }
                _ => {}
            }
            continue;
        }

        match ev {
            Event::Html(s) | Event::InlineHtml(s) => events.push(Event::Text(s)),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let safe_url = if is_safe_url(&dest_url) {
                    dest_url
                } else {
                    "#".into()
                };
                events.push(Event::Start(Tag::Link {
                    link_type,
                    dest_url: safe_url,
                    title,
                    id,
                }));
            }
            Event::Start(Tag::Table(align)) => {
                has_table = true;
                events.push(Event::Html(
                    r#"<div class="table-wrap overlay-scroll" tabindex="0" role="region" aria-label="Table">"#.into(),
                ));
                events.push(Event::Start(Tag::Table(align)));
            }
            Event::End(TagEnd::Table) => {
                events.push(Event::End(TagEnd::Table));
                events.push(Event::Html("</div>".into()));
            }
            Event::InlineMath(tex) => {
                let escaped = escape_html(&tex);
                events.push(Event::Html(
                    format!(r#"<span class="math-inline" data-tex="{escaped}">{escaped}</span>"#)
                        .into(),
                ));
            }
            Event::DisplayMath(tex) => {
                let escaped = escape_html(&tex);
                events.push(Event::Html(
                    format!(r#"<div class="math-display" data-tex="{escaped}">{escaped}</div>"#)
                        .into(),
                ));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_buf.clear();
                code_lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
            }
            other => events.push(other),
        }
    }

    if in_code_block {
        code_block_idx += 1;
        events.push(Event::Html(
            highlight_code_block(
                &code_lang,
                &code_buf,
                code_block_idx,
                cache,
                false,
            )
            .into(),
        ));
    }

    let mut html_out = String::with_capacity(input.len() * 2);
    push_html(&mut html_out, events.into_iter());
    if has_table {
        html_out = inject_th_scope_col(&html_out);
    }
    html_out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_raw_html_and_unsafe_links() {
        let md = r#"Hello <script>alert(1)</script> [bad](javascript:alert(1)) [ok](https://example.com)"#;
        let html = render_markdown_to_html(md);
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("javascript:"));
        assert!(html.contains(r##"href="#""##));
        assert!(html.contains(r#"href="https://example.com""#));
    }

    #[test]
    fn preserves_math_and_ignores_code_delimiters() {
        let md = "Inline $a_1 + b_2$ and \\(x_1\\)\n\n\\[\\frac{x}{y}\\]\n\n`\\(literal\\)`\n\n```tex\n\\[kept\\]\n```";
        let normalized = normalize_latex_delimiters(md);
        assert!(normalized.contains(r#"\[kept\]"#));

        let html = render_markdown_to_html(md);
        assert!(html.contains(r#"<span class="math-inline" data-tex="a_1 + b_2">"#));
        assert!(html.contains(r#"<span class="math-inline" data-tex="x_1">"#));
        assert!(html.contains(r#"<div class="math-display" data-tex="\frac{x}{y}">"#));
        assert!(!html.contains("<em>"));
        assert!(html.contains(r#"<code>\(literal\)</code>"#));
        assert!(!html.contains(r#"data-tex="kept""#));
    }

    #[test]
    fn highlights_code_block_and_renders_gfm_table() {
        let md = "```rust\nfn main() { let x = 42; }\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n";
        let html = render_markdown_to_html(md);
        assert!(html.contains(r#"class="code-block""#));
        assert!(html.contains(r#"class="code-header""#));
        assert!(html.contains(r#"<span class="code-lang">rust</span>"#));
        assert!(html.contains(r#"class="copy-btn""#));
        assert!(html.contains(r#"command="--copy""#));
        assert!(html.contains(r#"commandfor="code-1""#));
        assert!(html.contains(r#"<code id="code-1">"#));
        assert!(html.contains(r#"tabindex="0""#));
        assert!(html.contains(r#"role="region""#));
        assert!(html.contains(r#"style="color:"#));
        assert!(html.contains(r#"class="table-wrap overlay-scroll""#));
        assert!(html.contains("<table>"));
        assert!(html.contains("<thead>"));
        assert!(html.contains(r#"<th scope="col">"#));
        assert!(html.contains("<tbody>"));
    }

    #[test]
    fn normalize_latex_borrows_plain_markdown() {
        assert!(matches!(
            normalize_latex_delimiters("plain **markdown** $x$"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn highlight_cache_reuses_closed_blocks_with_byte_identical_output() {
        let mut cache = HighlightCache::default();
        let tick1 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1";
        let tick2 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1\ny = 2";
        let tick3 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1\ny = 2\n```\n\n```rust\nlet a = 1;\n```";
        let tick4 = "```rust\nlet a = 1;\n```\n\n```py\nx = 1\ny = 2\n```\n\n```rust\nlet a = 1;\n```\n\nDone.";

        let r1 = render_markdown_to_html_with_cache(tick1, &mut cache);
        assert_eq!(r1, render_markdown_to_html(tick1));
        assert_eq!(cache.hits(), 0);
        assert_eq!(cache.cached_blocks(), 1);

        let r2 = render_markdown_to_html_with_cache(tick2, &mut cache);
        assert_eq!(r2, render_markdown_to_html(tick2));
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.cached_blocks(), 1);

        let r3 = render_markdown_to_html_with_cache(tick3, &mut cache);
        assert_eq!(r3, render_markdown_to_html(tick3));
        assert!(r3.contains(r#"id="code-1""#));
        assert!(r3.contains(r#"id="code-3""#));
        assert_eq!(cache.hits(), 3);
        assert_eq!(cache.cached_blocks(), 2);

        let r4 = render_markdown_to_html_with_cache(tick4, &mut cache);
        assert_eq!(r4, render_markdown_to_html(tick4));
        assert_eq!(cache.hits(), 6);
        assert_eq!(cache.cached_blocks(), 2);
    }

    #[test]
    fn highlight_cache_streams_open_block_incrementally_with_byte_identical_output() {
        let mut lines: Vec<String> = Vec::with_capacity(100);
        lines.push("pub fn sample(n: usize) -> usize {".into());
        lines.push("    /* multi-line".into());
        lines.push("       block comment".into());
        lines.push("       spanning lines */".into());
        for i in 0..95 {
            lines.push(format!("    let v{i} = {iusize}usize + \"str_{i}\".len();", iusize = i));
        }
        lines.push("    v0".into());

        let mut cache = HighlightCache::default();
        let mut uncached_dur = std::time::Duration::ZERO;
        let mut cached_dur = std::time::Duration::ZERO;

        for end in (2..=lines.len()).step_by(2) {
            let mut body = lines[..end].join("\n");
            // Keep half the ticks ending on a partial line without trailing '\n'.
            if end % 4 == 0 {
                body.push_str("\n    let part");
            } else {
                body.push('\n');
            }
            let md = format!("```rust\n{body}");

            let t0 = std::time::Instant::now();
            let expected = render_markdown_to_html(&md);
            uncached_dur += t0.elapsed();

            let t1 = std::time::Instant::now();
            let actual = render_markdown_to_html_with_cache(&md, &mut cache);
            cached_dur += t1.elapsed();

            assert_eq!(actual, expected, "mismatch on tick end={end}");
        }

        let closed = format!("```rust\n{}\n```\n", lines.join("\n"));
        let t0 = std::time::Instant::now();
        let expected_closed = render_markdown_to_html(&closed);
        uncached_dur += t0.elapsed();

        let t1 = std::time::Instant::now();
        let actual_closed = render_markdown_to_html_with_cache(&closed, &mut cache);
        cached_dur += t1.elapsed();

        assert_eq!(actual_closed, expected_closed);
        assert!(
            cache.lines_highlighted() <= 160,
            "expected linear line highlighting (<=160), got {}",
            cache.lines_highlighted()
        );
        assert_eq!(cache.cached_blocks(), 1);
        eprintln!(
            "incremental highlight: lines_highlighted={}, uncached_ms={:.2}, cached_ms={:.2}",
            cache.lines_highlighted(),
            uncached_dur.as_secs_f64() * 1000.0,
            cached_dur.as_secs_f64() * 1000.0
        );
    }
}
