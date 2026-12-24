use std::cell::RefCell;

use crate::Line;

#[must_use]
pub fn osc8_open(url: &str) -> String {
  format!("\x1b]8;;{url}\x1b\\")
}

pub const OSC8_CLOSE: &str = "\x1b]8;;\x1b\\";

#[must_use]
pub fn resolve_link_href(target: &str) -> String {
  if target.starts_with('#') {
    return sanitize_control_bytes(target.to_string());
  }
  match url::Url::parse(target) {
    Ok(parsed) => parsed.to_string(),
    Err(_) => sanitize_control_bytes(target.to_string()),
  }
}

pub(crate) fn sanitize_control_bytes(target: String) -> String {
  if !target
    .as_bytes()
    .iter()
    .any(|&b| matches!(b, 0x00..=0x1f | 0x7f))
  {
    return target;
  }
  let mut out = Vec::with_capacity(target.len());
  for byte in target.bytes() {
    if matches!(byte, 0x00..=0x1f | 0x7f) {
      out.extend_from_slice(format!("%{byte:02X}").as_bytes());
    } else {
      out.push(byte);
    }
  }
  String::from_utf8(out).expect("utf-8 survives ASCII percent-encoding")
}

#[must_use]
pub fn hyperlinks_enabled() -> bool {
  if let Some(overridden) = OVERRIDE.with(|c| *c.borrow()) {
    return overridden;
  }
  let term_program = std::env::var("TERM_PROGRAM")
    .unwrap_or_default()
    .to_lowercase();
  let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
  let in_tmux_or_screen =
    std::env::var_os("TMUX").is_some() || term.starts_with("tmux") || term.starts_with("screen");
  if in_tmux_or_screen {
    return false;
  }
  if std::env::var_os("KITTY_WINDOW_ID").is_some() || term_program == "kitty" {
    return true;
  }
  if term_program == "ghostty"
    || term.contains("ghostty")
    || std::env::var_os("GHOSTTY_RESOURCES_DIR").is_some()
  {
    return true;
  }
  if std::env::var_os("WEZTERM_PANE").is_some() || term_program == "wezterm" {
    return true;
  }
  if std::env::var_os("ITERM_SESSION_ID").is_some() || term_program == "iterm.app" {
    return true;
  }
  matches!(term_program.as_str(), "vscode" | "alacritty")
}

thread_local! {
    static OVERRIDE: RefCell<Option<bool>> = const { RefCell::new(None) };
}

pub fn set_hyperlinks_override(enabled: Option<bool>) {
  OVERRIDE.with(|c| *c.borrow_mut() = enabled);
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRange {
  pub row: usize,
  pub start_col: usize,
  pub end_col: usize,
  pub url: String,
}

#[cfg(test)]
#[must_use]
pub fn frame_link_ranges(frame: &[Line]) -> Vec<LinkRange> {
  let mut ranges: Vec<LinkRange> = Vec::new();
  let mut carry: Option<(usize, usize, String)> = None;
  for row in 0..frame.len() {
    let mut col = 0usize;
    for span in &frame[row] {
      scan_span(&span.content, row, &mut col, &mut carry, &mut ranges);
    }
    if let Some((start_row, start_col, url)) = carry.take() {
      let _ = start_row;
      ranges.push(LinkRange {
        row,
        start_col,
        end_col: col,
        url: url.clone(),
      });
      if row + 1 < frame.len() {
        carry = Some((row + 1, 0, url));
      }
    }
  }
  ranges
}

#[cfg(test)]
fn scan_span(
  content: &str,
  row: usize,
  col: &mut usize,
  carry: &mut Option<(usize, usize, String)>,
  ranges: &mut Vec<LinkRange>,
) {
  let mut i = 0usize;
  while i < content.len() {
    if let Some(len) = crate::width::escape_len(&content[i..]) {
      let seq = &content[i..i + len];
      if seq.starts_with("\x1b]8;;") && !is_osc8_close(seq) {
        let url = &seq["\x1b]8;;".len()..];
        let url = url.strip_suffix("\x1b\\").unwrap_or(url);
        if let Some((start_row, start_col, url)) = carry.take() {
          ranges.push(LinkRange {
            row: start_row,
            start_col,
            end_col: *col,
            url,
          });
        }
        *carry = Some((row, *col, url.to_string()));
      } else if is_osc8_close(seq) {
        if let Some((start_row, start_col, url)) = carry.take() {
          ranges.push(LinkRange {
            row: start_row,
            start_col,
            end_col: *col,
            url,
          });
        }
      }
      i += len;
      continue;
    }
    let ch = content[i..].chars().next().expect("char at byte index");
    *col += crate::width::char_width(ch);
    i += ch.len_utf8();
  }
}

fn is_osc8_close(seq: &str) -> bool {
  seq == OSC8_CLOSE || seq == "\x1b]8;;\x07"
}

pub fn strip_osc8(line: &mut Line) {
  for span in line.iter_mut() {
    if span.content.contains("\x1b]8;;") {
      span.content = strip_osc8_content(&span.content);
    }
  }
}

/// # Panics
#[must_use]
pub fn strip_osc8_content(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut i = 0usize;
  while i < text.len() {
    if let Some(len) = crate::width::escape_len(&text[i..]) {
      let seq = &text[i..i + len];
      let is_open = seq.starts_with("\x1b]8;;") && !is_osc8_close(seq);
      if !is_open && !is_osc8_close(seq) {
        out.push_str(seq);
      }
      i += len;
      continue;
    }
    let ch = text[i..].chars().next().expect("char at byte index");
    out.push(ch);
    i += ch.len_utf8();
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Span;

  #[test]
  fn resolve_link_href_canonicalizes_parseable_targets() {
    assert_eq!(
      resolve_link_href("https://x.dev/a?b=1"),
      "https://x.dev/a?b=1"
    );
    assert_eq!(resolve_link_href("https://bare.dev"), "https://bare.dev/");
    assert_eq!(
      resolve_link_href("HTTPS://UPPER.COM/PATH"),
      "https://upper.com/PATH"
    );
    assert_eq!(resolve_link_href("mailto:a@b.dev"), "mailto:a@b.dev");
    assert_eq!(resolve_link_href("see docs"), "see docs");
    assert_eq!(resolve_link_href("#section"), "#section");
  }

  #[test]
  fn parse_bypass_targets_percent_encode_control_bytes() {
    assert_eq!(resolve_link_href("#a\x1b]52;c\x07b"), "#a%1B]52;c%07b");
    assert_eq!(resolve_link_href("not a url\x1b]8;;x"), "not a url%1B]8;;x");
    assert_eq!(resolve_link_href("#s\x7f"), "#s%7F");
    assert_eq!(resolve_link_href("#section"), "#section");
  }

  #[test]
  fn osc8_helpers_match_ts_format() {
    assert_eq!(
      osc8_open("https://x.dev/a"),
      "\x1b]8;;https://x.dev/a\x1b\\"
    );
    assert_eq!(OSC8_CLOSE, "\x1b]8;;\x1b\\");
  }

  #[test]
  fn frame_link_ranges_cover_label_cells() {
    let row0 = vec![
      Span::raw("see "),
      Span::raw(osc8_open("https://x.dev/a")),
      Span::raw("the docs"),
      Span::raw(OSC8_CLOSE),
    ];
    let row1 = vec![Span::raw("tail row")];
    let ranges = frame_link_ranges(&[row0, row1]);
    assert_eq!(
      ranges,
      vec![LinkRange {
        row: 0,
        start_col: 4,
        end_col: 12,
        url: "https://x.dev/a".to_string(),
      }]
    );
  }

  #[test]
  fn open_link_wraps_to_row_end_and_next_row() {
    let frame = vec![
      vec![Span::raw(osc8_open("https://x.dev")), Span::raw("abc")],
      vec![Span::raw("def"), Span::raw(OSC8_CLOSE)],
    ];
    let ranges = frame_link_ranges(&frame);
    assert_eq!(
      ranges,
      vec![
        LinkRange {
          row: 0,
          start_col: 0,
          end_col: 3,
          url: "https://x.dev".to_string(),
        },
        LinkRange {
          row: 1,
          start_col: 0,
          end_col: 3,
          url: "https://x.dev".to_string(),
        },
      ]
    );
  }

  #[test]
  fn strip_removes_only_osc8() {
    let mut line = vec![
      Span::raw(crate::osc133::ZONE_START),
      Span::raw("pre "),
      Span::raw(format!("{}txt{}", osc8_open("https://x"), OSC8_CLOSE)),
    ];
    strip_osc8(&mut line);
    let joined: String = line.iter().map(|s| s.content.as_str()).collect();
    assert_eq!(joined, "\x1b]133;A\x07pre txt");
    assert_eq!(
      strip_osc8_content("a\x1b]8;;https://y\x1b\\b\x1b]8;;\x1b\\c"),
      "abc"
    );
  }
}
