use super::chunk_selection;
use crate::input::editor::Editor;
use crate::input::prompt_highlight::{
  command_token, editor_chunk_highlights, editor_text_spans, find_arg_tokens, ArgTokenSpan,
};
use crate::preferences::theme::{Theme, ThemeBg, ThemeColor};
use crate::render::style::{Modifier, Style};
use crate::render::width::{str_width, truncate_to_width};
use crate::{Line, Span};
use eukhe_types::slash_commands::SlashCommandRegistry;

pub(crate) struct EditorBox {
  pub(crate) rows: Vec<Line>,
  pub(crate) cursor: Option<(usize, usize)>,
}

pub(crate) fn render(
  editor: &mut Editor,
  theme: &Theme,
  width: usize,
  terminal_rows: u16,
  header: Option<Line>,
  placeholder: Option<&str>,
) -> EditorBox {
  let plain = Style::default();
  let dim = theme.fg_style(ThemeColor::Dim);
  let bash_prompt = editor.bash_prompt_prefix();
  let vim_mode = editor.vim_mode_label();
  let prompt = if let Some(label) = vim_mode {
    format!("-- {label} -- ")
  } else {
    bash_prompt.unwrap_or("> ").to_string()
  };
  let prompt_style = if bash_prompt.is_some() {
    theme.fg_style(ThemeColor::BashMode)
  } else if vim_mode.is_some() {
    dim
  } else {
    plain
  };
  let prompt_width = str_width(&prompt);
  let input_width = width.saturating_sub(prompt_width).max(1);
  let (visible, scroll_offset, _hidden_above, hidden_below) =
    editor.visible_window(input_width, terminal_rows);
  let mut rows: Vec<Line> = Vec::new();
  if let Some(header) = header {
    rows.push(crate::render::width::truncate_line(&header, width, "..."));
  }
  if scroll_offset > 0 {
    rows.push(vec![Span::styled(
      format!("{} {scroll_offset} more", crate::render::glyphs::UP),
      dim,
    )]);
  }
  let content_offset = rows.len();
  let selection = editor.selection_range();
  let editor_lines = editor.get_lines();
  let registry = SlashCommandRegistry::builtin_cached();
  let include_bare_separator = editor_lines
    .first()
    .and_then(|first| command_token(first))
    .is_some_and(|token| registry.takes_argument(&token.name));
  let arg_token_spans: Vec<Vec<ArgTokenSpan>> = editor_lines
    .iter()
    .map(|line| find_arg_tokens(line, 0, include_bare_separator))
    .collect();
  let mut cursor: Option<(usize, usize)> = None;
  let ghost = editor.inline_hint();
  let placeholder_row = placeholder
    .filter(|_| ghost.is_none() && editor_lines.len() == 1 && editor_lines[0].is_empty());
  for (index, line) in visible.iter().enumerate() {
    let lead = if index == 0 && scroll_offset == 0 {
      Span::styled(prompt.to_string(), prompt_style)
    } else {
      Span::raw(" ".repeat(prompt_width))
    };
    if let (0, Some(text)) = (index, placeholder_row) {
      let text = truncate_to_width(text, input_width.saturating_sub(1), "");
      rows.push(vec![
        lead,
        Span::styled(" ".to_string(), plain.add_modifier(Modifier::REVERSED)),
        Span::styled(text, dim),
      ]);
      cursor = Some((content_offset, prompt_width));
      continue;
    }
    let mut row: Line = vec![lead];
    let text: &str = &line.text;
    let cursor_pos = line
      .has_cursor
      .then(|| line.cursor_pos.min(text.chars().count()));
    let command = (scroll_offset + index == 0)
      .then(|| command_token(text))
      .flatten();
    let highlights = editor_chunk_highlights(
      text,
      arg_token_spans
        .get(line.source_line)
        .map_or(&[][..], |spans| spans),
      line.source_start,
      command.as_ref(),
      cursor_pos,
    );
    let mut wrap_hint = false;
    let hint = if let Some(position) = cursor_pos {
      let (head, tail) = split_at_chars(text, position);
      let column = str_width(head) + prompt_width;
      cursor = Some((content_offset + index, column));
      ghost
        .as_deref()
        .filter(|_| tail.is_empty())
        .and_then(|hint| {
          visible_hint(hint, width.saturating_sub(column)).or_else(|| {
            let next = visible_hint(hint, input_width)?;
            wrap_hint = true;
            Some(next)
          })
        })
    } else {
      None
    };
    row.extend(editor_text_spans(
      theme,
      text,
      &highlights,
      chunk_selection(selection, line.source_line, line.source_start, text),
      cursor_pos.filter(|_| hint.is_none()),
      plain,
    ));
    if let Some((first, rest)) = hint {
      if wrap_hint {
        rows.push(row);
        row = vec![Span::raw(" ".repeat(prompt_width))];
        cursor = Some((rows.len(), prompt_width));
      }
      row.push(Span::styled(first, dim.add_modifier(Modifier::REVERSED)));
      if !rest.is_empty() {
        row.push(Span::styled(rest, dim));
      }
    }
    rows.push(row);
  }
  if hidden_below > 0 {
    rows.push(vec![Span::styled(
      format!("{} {hidden_below} more", crate::render::glyphs::DOWN),
      dim,
    )]);
  }
  EditorBox { rows, cursor }
}

fn visible_hint(hint: &str, room: usize) -> Option<(&str, String)> {
  use unicode_segmentation::UnicodeSegmentation;

  let hint = hint.split(char::is_control).next()?;
  let first = hint.graphemes(true).next()?;
  let width = crate::render::width::grapheme_width(first);
  if width == 0 || width > room {
    return None;
  }
  let rest = truncate_to_width(&hint[first.len()..], room - width, "");
  if first.trim().is_empty() && rest.trim().is_empty() {
    return None;
  }
  Some((first, rest))
}

pub(crate) fn overlay(editor: &Editor, theme: &Theme, width: usize) -> Vec<Line> {
  let Some(state) = editor.autocomplete_state() else {
    return Vec::new();
  };
  let bg = theme.bg_style(ThemeBg::ToolPanelBg);
  let selection = theme.soft_selection_style();
  let prompt_width = str_width(editor.bash_prompt_prefix().unwrap_or("> "));
  let input_width = width.saturating_sub(prompt_width).max(1);
  let border = theme.fg_style(ThemeColor::BorderMuted).patch(bg);
  let mut rows: Vec<Line> = vec![vec![Span::styled(
    crate::render::glyphs::RULE.repeat(width.max(1)),
    border,
  )]];
  let mut overlay = Vec::new();
  overlay.extend(state.render(theme, input_width));
  overlay.push(Vec::new());
  for mut line in overlay {
    let selected = line.iter().any(|span| span.style.bg.is_some());
    for span in &mut line {
      if span.style.bg.is_none() {
        span.style = span.style.patch(bg);
      }
    }
    let used = crate::render::width::line_width(&line);
    let edge = if selected { bg.patch(selection) } else { bg };
    let mut row: Line = vec![Span::styled(" ".repeat(prompt_width), edge)];
    row.extend(line);
    row.push(Span::styled(
      " ".repeat(input_width.saturating_sub(used)),
      edge,
    ));
    rows.push(row);
  }
  rows
}

fn split_at_chars(text: &str, at: usize) -> (&str, &str) {
  if let Some((index, _)) = text.char_indices().nth(at) {
    (&text[..index], &text[index..])
  } else {
    (text, "")
  }
}
