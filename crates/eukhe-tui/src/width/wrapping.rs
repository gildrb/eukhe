//! Wrap styled text without joining runs across span boundaries.
use super::{char_width, is_whitespace_char, str_width};
use crate::{Line, Span};

// Borrow token slices directly from each input span. Span boundaries remain
// token boundaries, matching the original styled-line wrapping behavior.
pub(super) fn render(line: &Line, width: usize) -> Vec<Line> {
    if width == 0 || super::line_width(line) <= width {
        return vec![line.clone()];
    }
    let mut rows = Vec::new();
    let mut current = Vec::new();
    let mut current_width = 0;
    for span in line {
        let mut rest = span.content.as_str();
        while !rest.is_empty() {
            let is_ws = is_whitespace_char(rest.chars().next().expect("nonempty token"));
            let end = rest
                .char_indices()
                .find(|(_, c)| is_whitespace_char(*c) != is_ws)
                .map_or(rest.len(), |(index, _)| index);
            let token = &rest[..end];
            rest = &rest[end..];
            let token_width = str_width(token);
            if token_width > width && !is_ws {
                if !current.is_empty() {
                    rows.push(std::mem::take(&mut current));
                }
                current_width = 0;
                for c in token.chars() {
                    let w = char_width(c);
                    if current_width > 0 && current_width + w > width {
                        rows.push(std::mem::take(&mut current));
                        current_width = 0;
                    }
                    super::push_char(&mut current, span.style, c);
                    current_width += w;
                }
                continue;
            }
            if current_width + token_width > width && current_width > 0 {
                while let Some(last) = current.last_mut() {
                    let len = last.content.trim_end().len();
                    if len > 0 {
                        last.content.truncate(len);
                        break;
                    }
                    current.pop();
                }
                rows.push(std::mem::take(&mut current));
                current_width = 0;
                if is_ws {
                    continue;
                }
            }
            current.push(Span::styled(token, span.style));
            current_width += token_width;
        }
    }
    if !current.is_empty() || rows.is_empty() {
        rows.push(current);
    }
    rows
}
