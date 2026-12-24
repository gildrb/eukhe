use super::{
  line_diff, spacer, str_width, text_rows, truncate_line, wrap_text, ColorMode, Detail, DiffOp,
  Line, RefinementEditRow, RefinementOutcomeRow, Span, Theme, ThemeBg, ThemeColor,
};

struct Output(Vec<Line>);

fn styled_line<'a>(
  parts: impl IntoIterator<Item = (&'a str, Option<ThemeColor>)>,
  theme: &Theme,
) -> Line {
  parts
    .into_iter()
    .map(|(text, color)| Span::styled(text, color.map_or_default(|color| theme.fg_style(color))))
    .collect()
}

impl Output {
  fn blank(&mut self) {
    self.0.push(spacer());
  }
  fn text<'a>(
    &mut self,
    parts: impl IntoIterator<Item = (&'a str, Option<ThemeColor>)>,
    theme: &Theme,
    width: usize,
  ) {
    self.0.extend(text_rows(&styled_line(parts, theme), width));
  }

  fn branch_text<'a>(
    &mut self,
    parts: impl IntoIterator<Item = (&'a str, Option<ThemeColor>)>,
    theme: &Theme,
    width: usize,
  ) {
    let line = styled_line(parts, theme);
    self
      .0
      .extend(crate::branch::branch_block(&line, theme, width));
  }

  fn continuation_text<'a>(
    &mut self,
    parts: impl IntoIterator<Item = (&'a str, Option<ThemeColor>)>,
    theme: &Theme,
    width: usize,
  ) {
    let content_width = crate::branch::branch_content_width(width);
    let line = styled_line(parts, theme);
    if line.iter().all(|span| span.content.trim().is_empty()) {
      return;
    }
    for source in crate::branch::split_line_on_newlines(&line) {
      for wrapped in crate::width::wrap_line(&source, content_width) {
        let mut row: Line = vec![Span::raw(crate::branch::BRANCH_INDENT.to_string())];
        row.extend(wrapped);
        self.0.push(crate::width::truncate_line(&row, width, ""));
      }
    }
  }
}

pub(crate) fn render_refinement_outcome(
  row: &RefinementOutcomeRow,
  detail: Detail,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let mut out = Output(Vec::new());
  out.blank();
  out.text(
    [(
      format!("{} {}", crate::glyphs::NOTICE, row.header).as_str(),
      Some(ThemeColor::RefinementHeader),
    )],
    theme,
    width,
  );
  let summary = if row.summary.trim().is_empty() {
    "No summary was recorded for this harness change."
  } else {
    row.summary.trim()
  };
  let color = ThemeColor::RefinementSummary;
  if detail.tool_output_expanded() {
    out.branch_text([(summary, Some(color))], theme, width);
    out.blank();
    out.continuation_text([(row.meta.as_str(), Some(ThemeColor::Dim))], theme, width);
    for edit in &row.edits {
      out.blank();
      edit_section_rows(edit, theme, width, &mut out);
    }
  } else {
    out.0.extend(collapsed_summary_rows(
      summary,
      theme.fg_style(color),
      width,
    ));
  }
  out.0
}

fn collapsed_summary_rows(summary: &str, style: crate::style::Style, width: usize) -> Vec<Line> {
  let text = summary.split_whitespace().collect::<Vec<_>>().join(" ");
  let content_width = width.saturating_sub(1).max(1);
  let mut lines = wrap_text(&text, content_width);
  if lines.len() > 2 {
    lines.truncate(2);
    lines[1].push(Span::raw(" ..."));
    lines[1] = truncate_line(&lines[1], content_width, crate::glyphs::ELLIPSIS);
  }
  for line in &mut lines {
    if let Some(first) = line.first_mut() {
      first.content.insert(0, ' ');
    }
    for span in line {
      span.style = style;
    }
  }
  lines
}

fn edit_section_rows(edit: &RefinementEditRow, theme: &Theme, width: usize, out: &mut Output) {
  out.branch_text(
    edit
      .label
      .iter()
      .map(|part| (part.text.as_str(), part.color)),
    theme,
    width,
  );
  for field in &edit.fields {
    out.continuation_text(
      [(field.label.as_str(), Some(ThemeColor::Muted))],
      theme,
      width,
    );
    match &field.change {
      None => out.continuation_text([(field.value.join("\n").as_str(), None)], theme, width),
      Some((removed, added)) => {
        rich_change_rows(removed, added, theme, width, out);
      }
    }
  }
  if let Some(reason) = &edit.reason {
    out.continuation_text(
      [(
        format!("Reason: {reason}").as_str(),
        Some(ThemeColor::Muted),
      )],
      theme,
      width,
    );
  }
}

fn rich_change_rows(
  removed: &[String],
  added: &[String],
  theme: &Theme,
  width: usize,
  out: &mut Output,
) {
  let block_width = crate::branch::branch_content_width(width);
  let line_num_width = removed.len().max(added.len()).to_string().len();
  let mut old_num = 1usize;
  let mut new_num = 1usize;
  for op in line_diff(removed, added) {
    let (prefix, num, line, gutter_color, background) = match op {
      DiffOp::Context(line) => {
        let num = old_num;
        old_num += 1;
        new_num += 1;
        (
          ' ',
          num,
          line,
          ThemeColor::ToolDiffContext,
          ThemeBg::ToolPanelBg,
        )
      }
      DiffOp::Removed(line) => {
        let num = old_num;
        old_num += 1;
        (
          '-',
          num,
          line,
          ThemeColor::ToolDiffRemoved,
          ThemeBg::ToolDiffRemovedBg,
        )
      }
      DiffOp::Added(line) => {
        let num = new_num;
        new_num += 1;
        (
          '+',
          num,
          line,
          ThemeColor::ToolDiffAdded,
          ThemeBg::ToolDiffAddedBg,
        )
      }
    };
    let gutter = format!(" {num:>line_num_width$} {prefix} ");
    let content = line.replace('\t', "   ");
    let content_width = block_width.saturating_sub(str_width(&gutter)).max(1);
    let (bg, content_color) = if prefix != ' ' && theme.mode != ColorMode::TrueColor {
      (ThemeBg::ToolPanelBg, gutter_color)
    } else {
      (background, ThemeColor::MdCodeBlock)
    };
    let wrapped = wrap_text(&content, content_width);
    for (index, wrapped_line) in wrapped.into_iter().enumerate() {
      let mut row: Line = Vec::new();
      if index == 0 {
        row.push(Span::styled(
          gutter.clone(),
          theme.fg_style(gutter_color).patch(theme.bg_style(bg)),
        ));
      } else {
        row.push(Span::styled(
          " ".repeat(str_width(&gutter)),
          theme.bg_style(bg),
        ));
      }
      for span in wrapped_line {
        row.push(Span::styled(
          span.content,
          theme.fg_style(content_color).patch(theme.bg_style(bg)),
        ));
      }
      let mut inset = vec![Span::raw(crate::branch::BRANCH_INDENT)];
      inset.extend(crate::chat::pad_to(row, block_width, theme.bg_style(bg)));
      let inset = crate::width::truncate_line(&inset, width, "");
      out.0.push(inset);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn change_rows_render_full_context_diff() {
    let theme = Theme::builtin("forge", ColorMode::TrueColor);
    let mut out = Output(Vec::new());
    rich_change_rows(
      &["alpha".to_string(), "beta".to_string()],
      &["alpha".to_string(), "gamma".to_string()],
      &theme,
      40,
      &mut out,
    );
    let rows = out.0;
    let text: Vec<String> = rows
      .iter()
      .map(|r| {
        r.iter()
          .map(|s| s.content.as_str())
          .collect::<String>()
          .trim_end()
          .to_string()
      })
      .collect();
    assert_eq!(
      text,
      vec![
        "     1   alpha".to_string(),
        "     2 - beta".to_string(),
        "     2 + gamma".to_string(),
      ],
      "{text:?}"
    );
    assert_eq!(
      rows[1][1].style,
      theme
        .fg_style(ThemeColor::ToolDiffRemoved)
        .patch(theme.bg_style(ThemeBg::ToolDiffRemovedBg))
    );
    assert_eq!(
      rows[2][1].style,
      theme
        .fg_style(ThemeColor::ToolDiffAdded)
        .patch(theme.bg_style(ThemeBg::ToolDiffAddedBg))
    );
  }

  #[test]
  fn change_rows_never_overflow_tiny_viewports() {
    let theme = Theme::builtin("forge", ColorMode::TrueColor);
    for width in 0..=8 {
      let mut out = Output(Vec::new());
      rich_change_rows(
        &["one".to_string()],
        &["two".to_string()],
        &theme,
        width,
        &mut out,
      );
      let rows = out.0;
      for row in &rows {
        let total = crate::width::line_width(row);
        assert!(total <= width, "width {width} painted {total}");
      }
    }
  }
}
