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
