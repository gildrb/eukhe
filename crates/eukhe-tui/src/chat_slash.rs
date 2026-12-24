use crate::rows::Gutter;
use crate::theme::{Theme, ThemeBg, ThemeColor};
use crate::{Line, Span};

#[must_use]
pub fn render_slash_command(text: &str, theme: &Theme, width: usize) -> Vec<Line> {
  let gutter = Gutter::User;
  let bg = theme.bg_style(ThemeBg::UserMessageBg);
  let mut mark = Some(Span::styled(
    crate::glyphs::MARK_USER,
    bg.patch(theme.fg_style(ThemeColor::Accent)),
  ));
  let mut lines: Vec<Line> = source_paragraphs(text, theme)
    .iter()
    .flat_map(|paragraph| crate::width::wrap_line(paragraph, gutter.body_width(width)))
    .collect();
  if lines.is_empty() {
    lines.push(Vec::new());
  }
  let mut rows: Vec<Line> = lines
    .into_iter()
    .map(|line| {
      let row: Line = match mark.take() {
        Some(mark) => gutter.lead(Some(mark), theme),
        None => gutter.hang(theme),
      }
      .into_iter()
      .chain(line)
      .map(|span| Span::styled(span.content, bg.patch(span.style)))
      .collect();
      crate::chat::pad_to(row, width, bg)
    })
    .collect();
  crate::osc133::mark_message(&mut rows);
  rows
}

fn source_paragraphs(text: &str, theme: &Theme) -> Vec<Line> {
  let mut styled: Line = Vec::new();
  let mut offset = 0usize;
  for span in crate::prompt_highlight::slash_command_source_spans(text) {
    if span.start > offset {
      styled.push(Span::raw(crate::prompt_highlight::char_slice(
        text, offset, span.start,
      )));
    }
    styled.push(theme.fg(
      span.color,
      crate::prompt_highlight::char_slice(text, span.start, span.end),
    ));
    offset = span.end;
  }
  let total = text.chars().count();
  if offset < total {
    styled.push(Span::raw(crate::prompt_highlight::char_slice(
      text, offset, total,
    )));
  }
  let mut paragraphs: Vec<Line> = vec![Vec::new()];
  for span in &styled {
    for (index, part) in span.content.split('\n').enumerate() {
      if index > 0 {
        paragraphs.push(Vec::new());
      }
      if !part.is_empty() {
        paragraphs
          .last_mut()
          .expect("paragraph list starts non-empty")
          .push(Span::styled(part, span.style));
      }
    }
  }
  paragraphs
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::osc133;
  use crate::style::Style;
  use crate::theme::{ColorMode, Theme, ThemeColor};

  fn theme() -> Theme {
    Theme::builtin("forge", ColorMode::TrueColor)
  }

  fn echo_rows(text: &str, width: usize) -> Vec<Line> {
    render_slash_command(text, &theme(), width)
      .into_iter()
      .map(|mut row| {
        osc133::strip(&mut row);
        row
      })
      .collect()
  }

  fn plain(rows: &[Line]) -> Vec<String> {
    rows
      .iter()
      .map(|l| l.iter().map(|s| s.content.as_str()).collect::<String>())
      .collect()
  }

  #[test]
  fn echo_row_uses_the_user_gutter() {
    let rows = render_slash_command("/auto status", &theme(), 40);
    assert!(osc133::row_markers(&rows[0]).end);
    assert_eq!(
      plain(&echo_rows("/auto status", 40)),
      vec![format!(" > {}", "/auto status") + &" ".repeat(40 - 3 - 12)]
    );
  }

  #[test]
  fn echo_row_wraps_long_args() {
    let text = plain(&echo_rows("/auto make the verifier pass everywhere", 30));
    assert_eq!(text.len(), 2);
    assert!(text[0].starts_with(" > /auto make the verifier"));
    assert!(text[1].starts_with("   pass everywhere"));
  }

  fn spans_of(row: &Line) -> Vec<(String, Style)> {
    row.iter().map(|s| (s.content.clone(), s.style)).collect()
  }

  fn echo_styles() -> (Style, Style, Style, Style, Style) {
    let theme = theme();
    let bg = theme
      .bg_style(ThemeBg::UserMessageBg)
      .bg
      .expect("the user-message background is set");
    let on_bg = |style: Style| Style::default().bg(bg).patch(style);
    (
      on_bg(theme.fg_style(ThemeColor::Accent)),
      on_bg(theme.fg_style(ThemeColor::Success)),
      on_bg(theme.fg_style(ThemeColor::MdLink)),
      Style::default().bg(bg),
      theme.bg_style(ThemeBg::UserMessageBg),
    )
  }

  #[test]
  fn echo_row_styles_command_and_tokens_like_ts() {
    let (accent, success, md_link, plain, pad) = echo_styles();
    let rows = echo_rows("/compact fix @Cargo.toml --quiet", 60);
    let styled = spans_of(&rows[0]);
    assert_eq!(
      styled,
      vec![
        (" ".to_string(), pad),
        (">".to_string(), accent),
        (" ".to_string(), pad),
        ("/compact".to_string(), accent),
        (" fix ".to_string(), plain),
        ("@Cargo.toml".to_string(), success),
        (" ".to_string(), plain),
        ("--quiet".to_string(), md_link),
        (" ".repeat(25), pad),
      ]
    );
    let rows = echo_rows("plain echo text", 60);
    let styled = spans_of(&rows[0]);
    assert_eq!(
      styled,
      vec![
        (" ".to_string(), pad),
        (">".to_string(), accent),
        (" ".to_string(), pad),
        ("plain echo text".to_string(), accent),
        (" ".repeat(42), pad),
      ]
    );
    let rows = echo_rows("/nope x -- y", 60);
    let styled = spans_of(&rows[0]);
    assert!(
      styled.iter().any(|(t, s)| t == "/nope" && *s == accent),
      "unrecognized commands accent: {styled:?}"
    );
    assert!(
      !styled.iter().any(|(t, _)| t == "--"),
      "a no-argument command does not get the separator pattern: {styled:?}"
    );
  }

  #[test]
  fn echo_row_token_forms_follow_the_engine_pattern() {
    let (_, success, md_link, _, _) = echo_styles();
    let rows = echo_rows(r#"/new @"my file" --draft"#, 60);
    let styled = spans_of(&rows[0]);
    assert!(
      styled
        .iter()
        .any(|(t, s)| t == "@\"my file\"" && *s == success),
      "quoted @path keeps its spaces: {styled:?}"
    );
    assert!(styled.iter().any(|(t, s)| t == "--draft" && *s == md_link));
    let rows = echo_rows("/new x -- y", 60);
    let styled = spans_of(&rows[0]);
    assert!(styled.iter().any(|(t, s)| t == "--" && *s == md_link));
  }

  #[test]
  fn echo_row_keeps_token_color_across_the_wrap() {
    let rows = echo_rows("/new @01234567890123456789012 tail", 20);
    let (_, success, _, _, _) = echo_styles();
    let styled: Vec<Vec<(String, Style)>> = rows.iter().map(spans_of).collect();
    let token_parts: Vec<String> = styled
      .iter()
      .flatten()
      .filter(|(_, s)| *s == success)
      .map(|(t, _)| t.clone())
      .collect();
    assert_eq!(
      token_parts,
      vec!["@012345678901234".to_string(), "56789012".to_string()]
    );
    assert!(
      styled
        .iter()
        .flatten()
        .any(|(t, s)| t == "tail" && *s != success),
      "the plain word after the token stays default-fg: {styled:?}"
    );
  }
}
