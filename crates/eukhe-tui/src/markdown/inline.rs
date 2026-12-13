use super::MarkdownStyle;
use crate::style::Modifier;
use crate::{Line, Span};
/// Inline rendering: bold, italic, strikethrough, code, links.
#[must_use]
pub fn render_inline(text: &str, style: &MarkdownStyle) -> Line {
    render_inline_with_url_slots(text, style).0
}

/// The same inline render, plus the `link_url` slot indices: which
/// spans of the returned line carry a link's `[url]` bracket, in
/// ascending span order. Style-tapering callers (headings) preserve
/// those spans by origin -- a code or body span that merely renders in
/// the `link_url` style (a theme whose colors collide) is not a slot
/// and tapers like any other span.
#[must_use]
pub(crate) fn render_inline_with_url_slots(
    text: &str,
    style: &MarkdownStyle,
) -> (Line, Vec<usize>) {
    let mut output = InlineOutput::default();
    output.render(text, style, false);
    (output.spans, output.url_slots)
}

/// Each recursive render applies its own emphasis to the spans it emits. Apply
/// the enclosing modifier once, when appending the child spans. URL slots
/// are positions in the final line, independent of style collisions.
#[derive(Default)]
struct InlineOutput {
    spans: Line,
    url_slots: Vec<usize>,
}

impl InlineOutput {
    fn plain(&mut self, text: &str, style: &MarkdownStyle) {
        if !text.is_empty() {
            self.spans.push(Span::styled(text, style.body));
        }
    }

    /// Wrap only the label in OSC 8. The bracket is visible text, so both
    /// explicit and automatic links must sanitize its control bytes too.
    fn link(&mut self, start: usize, label: &str, url: &str, style: &MarkdownStyle) {
        // Even an empty label renders a single empty span.
        let spans = &mut self.spans[start..];
        for span in &mut *spans {
            span.style = span.style.add_modifier(Modifier::UNDERLINED);
        }
        if crate::hyperlinks::hyperlinks_enabled() {
            let href = crate::hyperlinks::resolve_link_href(url);
            spans[0]
                .content
                .insert_str(0, &crate::hyperlinks::osc8_open(&href));
            spans[spans.len() - 1]
                .content
                .push_str(crate::hyperlinks::OSC8_CLOSE);
        }
        if label != url && url.strip_prefix("mailto:") != Some(label) {
            let shown = crate::hyperlinks::sanitize_control_bytes(url.to_owned());
            self.url_slots.push(self.spans.len());
            self.spans
                .push(Span::styled(format!(" [{shown}]"), style.link_url));
        }
    }

    /// Inside a link label, marked disables bare URLs but still accepts
    /// angle autolinks. Keep offsets into the original for zero-copy slices.
    fn render(&mut self, text: &str, style: &MarkdownStyle, in_link: bool) {
        let start = self.spans.len();
        let chars: Vec<char> = text.chars().collect();
        let offsets: Vec<usize> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        let slice = |from: usize, to: usize| &text[offsets[from]..offsets[to]];
        let line_has_at = text.contains('@');
        let mut plain = 0;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '`' {
                if let Some(close) = find_closing(&chars, i + 1, c, 1) {
                    self.plain(slice(plain, i), style);
                    self.spans
                        .push(Span::styled(slice(i + 1, close), style.code));
                    i = close + 1;
                    plain = i;
                    continue;
                }
            }
            if c == '[' {
                if let Some((end_label, close)) = link_bounds(&chars, i + 1) {
                    self.plain(slice(plain, i), style);
                    let label = slice(i + 1, end_label);
                    let url = slice(end_label + 2, close);
                    let first = self.spans.len();
                    self.render(label, style, true);
                    self.link(first, label, url, style);
                    i = close + 1;
                    plain = i;
                    continue;
                }
            }
            if let Some((len, close, modifier)) = emphasis(&chars, i, style) {
                let inner = slice(i + len, close);
                if len == 3 || !inner.trim().is_empty() {
                    self.plain(slice(plain, i), style);
                    if len == 3 {
                        // Triple emphasis is literal, including empty or blank text.
                        self.spans
                            .push(Span::styled(inner, style.body.add_modifier(modifier)));
                    } else {
                        let first = self.spans.len();
                        self.render(inner, style, in_link);
                        for span in &mut self.spans[first..] {
                            span.style = span.style.add_modifier(modifier);
                        }
                    }
                    i = close + len;
                    plain = i;
                    continue;
                }
                i += 1;
                continue;
            }
            // Only attempt the bare-url regex for a feasible prefix.
            let rest = &text[offsets[i]..];
            let token = if c == '<' {
                crate::autolink::angle_token(rest)
            } else if !in_link && crate::autolink::bare_candidate(&chars, i, line_has_at) {
                crate::autolink::bare_token(rest)
            } else {
                None
            };
            let Some(token) = token else {
                i += 1;
                continue;
            };
            self.plain(slice(plain, i), style);
            let first = self.spans.len();
            self.spans
                .push(Span::styled(token.text.clone(), style.body));
            self.link(first, &token.text, &token.href, style);
            i += token.raw.chars().count();
            plain = i;
        }
        self.plain(&text[offsets[plain]..], style);
        if self.spans.len() == start {
            self.spans.push(Span::raw(""));
        }
    }
}

/// Parentheses in destinations balance. Backslash-escaped characters
/// remain verbatim and never count toward the balance.
fn link_bounds(chars: &[char], from: usize) -> Option<(usize, usize)> {
    let label = find_closing(chars, from, ']', 1)?;
    if chars.get(label + 1) != Some(&'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = label + 2;
    while i < chars.len() {
        if chars[i] == ')' {
            if depth == 0 {
                return Some((label, i));
            }
            depth -= 1;
        } else if chars[i] == '(' {
            depth += 1;
        } else if chars[i] == '\\' {
            i += 1;
        }
        i += 1;
    }
    None
}

fn emphasis(chars: &[char], i: usize, style: &MarkdownStyle) -> Option<(usize, usize, Modifier)> {
    let c = chars[i];
    if !matches!(c, '*' | '_' | '~') {
        return None;
    }
    if c != '~' && chars[i..].starts_with(&[c; 3]) {
        if let Some(close) = find_closing(chars, i + 3, c, 3) {
            return Some((3, close, style.bold | style.italic));
        }
    }
    let (len, modifier) = if c == '~' {
        if chars.get(i + 1) != Some(&c) {
            return None;
        }
        (2, style.strikethrough)
    } else if chars.get(i + 1) == Some(&c) {
        (2, style.bold)
    } else {
        (1, style.italic)
    };
    find_closing(chars, i + len, c, len).map(|close| (len, close, modifier))
}

fn find_closing(chars: &[char], from: usize, delim: char, len: usize) -> Option<usize> {
    chars[from..]
        .windows(len)
        .position(|run| run.iter().all(|&c| c == delim))
        .map(|offset| from + offset)
}
