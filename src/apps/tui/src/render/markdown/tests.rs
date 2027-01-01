use super::*;

fn legacy_wrap_spans_into(spans: &[Span], width: usize, out: &mut geometry::WrapOutput<'_>) {
  if width == 0 {
    for span in spans {
      out.push(&span.content, span.style);
    }
    out.finish_row(/*trim*/ false);
    return;
  }
  let joined_width: usize = spans.iter().map(|s| str_width(&s.content)).sum();
  if joined_width <= width {
    for span in spans {
      out.push(&span.content, span.style);
    }
    out.finish_row(/*trim*/ false);
    return;
  }
  let mut tokens: Vec<(String, Style)> = Vec::new();
  for span in spans {
    let mut word = String::new();
    for ch in span.content.chars() {
      if ch == ' ' {
        if !word.is_empty() {
          tokens.push((std::mem::take(&mut word), span.style));
        }
        match tokens.last_mut() {
          Some((text, _)) if text.chars().all(|c| c == ' ') => text.push(' '),
          _ => tokens.push((" ".to_string(), span.style)),
        }
      } else {
        word.push(ch);
      }
    }
    if !word.is_empty() {
      tokens.push((word, span.style));
    }
  }

  let mut col = 0usize;
  let mut i = 0usize;
  while i < tokens.len() {
    let (text, style) = &tokens[i];
    let w = str_width(text);
    if col + w > width && out.has_content {
      out.finish_row(/*trim*/ true);
      col = 0;
      if text.trim().is_empty() {
        i += 1;
        continue;
      }
    }
    let mut rest = text.clone();
    let style = *style;
    while str_width(&rest) + col > width {
      let mut take = String::new();
      let mut tw = 0usize;
      let mut taken = 0usize;
      while taken < rest.len() {
        if let Some(len) = crate::render::width::escape_len(&rest[taken..]) {
          take.push_str(&rest[taken..taken + len]);
          taken += len;
          continue;
        }
        let c = rest[taken..].chars().next().expect("char at boundary");
        let cw = crate::render::width::char_width(c);
        if tw + cw + col > width {
          break;
        }
        take.push(c);
        tw += cw;
        taken += c.len_utf8();
      }
      if take.is_empty() {
        break;
      }
      out.push(&take, style);
      out.finish_row(/*trim*/ false);
      col = 0;
      rest = rest[taken..].to_string();
    }
    col += str_width(&rest);
    out.push(&rest, style);
    i += 1;
  }
  out.finish_row(/*trim*/ false);
}

fn legacy_wrap_spans(spans: &[Span], width: usize, out: &mut Vec<Line>) {
  legacy_wrap_spans_into(spans, width, &mut geometry::WrapOutput::render(out));
}

fn assert_wrap_parity(spans: &[Span], widths: &[usize]) {
  for &width in widths {
    let mut legacy: Vec<Line> = Vec::new();
    legacy_wrap_spans(spans, width, &mut legacy);
    let mut current: Vec<Line> = Vec::new();
    wrap_spans(spans, width, Style::default(), &mut current);
    assert_eq!(
      legacy, current,
      "wrap parity (styled spans) broke at width {width}: spans={spans:?}"
    );
  }
}

#[test]
fn wrap_parity_ascii_monowords_bounded() {
  for len in [81usize, 160, 1024, 4096] {
    let spans = vec![Span::styled("x".repeat(len), Style::default())];
    assert_wrap_parity(&spans, &[1, 2, 3, 7, 79, 80, 81, 200]);
  }
  let spans = vec![Span::styled(
    format!("lead {}", "b".repeat(4000)),
    Style::default(),
  )];
  assert_wrap_parity(&spans, &[3, 7, 20, 80, 81]);
}

#[test]
fn wrap_parity_zwj_family_and_affixes() {
  let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
  for token in [
    format!("aa{family}aaa"),
    family.to_string(),
    format!("a{family}"),
    format!("{family}a"),
    format!("aa{family}aa"),
    format!("\u{200D}{family}"),
    format!("{family}\u{200D}"),
    format!("aaa {family} aaa"),
  ] {
    let spans = vec![Span::styled(token, Style::default())];
    assert_wrap_parity(&spans, &[1, 2, 3, 4, 5, 6, 7, 8, 12, 40]);
  }
}

#[test]
fn wrap_parity_mixed_unicode_escapes_tabs() {
  let bodies = [
    format!("{}  ", "\u{1F468}\u{1F3FD}\u{200D}\u{1F33E}".repeat(64)),
    format!("{} ", "\u{1F1FA}\u{1F1F8}\u{1F1EB}\u{1F1F7}".repeat(64)),
    format!("{} ", "e\u{0301}".repeat(300)),
    format!("{} a", "\u{0605}".repeat(120)),
    "a\tb c\t\td ".repeat(64),
    format!("\u{1b} lone {}", "y".repeat(300)),
    format!("\u{1b}[31 unterminated {}", "m".repeat(300)),
    format!(
      "\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\ {}",
      "z".repeat(300)
    ),
  ];
  for body in bodies {
    let spans = vec![Span::styled(body, Style::default())];
    assert_wrap_parity(&spans, &[1, 2, 3, 4, 5, 7, 9, 12, 40, 80]);
  }
  let spans = vec![
    Span::styled(
      "intro ".to_string(),
      Style::default().add_modifier(Modifier::BOLD),
    ),
    Span::styled(
      "q".repeat(2000),
      Style::default().add_modifier(Modifier::ITALIC),
    ),
    Span::styled(" tail words here".to_string(), Style::default()),
  ];
  assert_wrap_parity(&spans, &[1, 2, 4, 9, 17, 60, 80]);
}

#[test]
fn wrap_parity_fits_exactly_and_edges() {
  let spans = vec![Span::styled("abcdefgh".to_string(), Style::default())];
  assert_wrap_parity(&spans, &[0, 1, 7, 8, 9, 100]);
  let spans = vec![Span::styled(String::new(), Style::default())];
  assert_wrap_parity(&spans, &[0, 1, 80]);
}

#[test]
fn wrap_stress_megabyte_monoword_candidate_only() {
  let token = "x".repeat(1 << 20);
  let spans = vec![Span::styled(token.clone(), Style::default())];
  let width = 80usize;
  let mut current: Vec<Line> = Vec::new();
  wrap_spans(&spans, width, Style::default(), &mut current);
  assert_eq!(
    current.len(),
    token.len().div_ceil(width),
    "exact ASCII row count"
  );
  let joined: String = current
    .iter()
    .flat_map(|line| line.iter().map(|span| span.content.as_str()))
    .collect();
  assert_eq!(joined, token, "hard-broken rows round-trip");
}

#[test]
fn heading_and_paragraph() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("# Title\n\nBody text here", 40, &style);
  assert_eq!(lines.len(), 3);
  assert_eq!(lines[0][0].content, "Title");
  assert!(lines[1].is_empty(), "the space row is empty");
  let joined: String = lines[2].iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "Body text here");
  let adjacent = render_markdown("# Title\nBody text here", 40, &style);
  assert_eq!(adjacent.len(), 3);
}

#[test]
fn heading_link_wraps_keeps_the_affordance_and_counts() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let lines = render_markdown("# [docs](https://x.dev/a)", 40, &style);
  assert_eq!(lines.len(), 1);
  let label = &lines[0][0];
  assert!(label.style.add_modifier.contains(Modifier::UNDERLINED));
  assert_eq!(label.style.fg, style.heading.fg);
  assert_eq!(lines[0].len(), 1);
  let visible: String = lines[0]
    .iter()
    .map(|s| crate::render::hyperlinks::strip_osc8_content(&s.content))
    .collect();
  assert_eq!(visible, "docs");
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let rows = render_markdown("# [docs](https://x.dev/a)", 20, &style);
  assert_eq!(rows.len(), 2, "rows: {rows:?}");
  assert_eq!(rows[1][0].style.fg, style.link_url.fg);
  let visible: Vec<String> = rows
    .iter()
    .map(|l| {
      l.iter()
        .map(|s| crate::render::hyperlinks::strip_osc8_content(&s.content))
        .collect::<String>()
    })
    .collect();
  assert_eq!(
    visible,
    vec!["docs".to_string(), "[https://x.dev/a]".to_string()]
  );
  assert_eq!(crate::render::hyperlinks::frame_link_ranges(&rows), []);
  let ranges = crate::render::hyperlinks::frame_link_ranges(&lines);
  assert_eq!(ranges.len(), 1, "one clickable region: {ranges:?}");
  assert_eq!(
    (ranges[0].row, ranges[0].start_col, ranges[0].end_col),
    (0, 0, 4)
  );
  assert_eq!(ranges[0].url, "https://x.dev/a");
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn heading_tapers_code_and_body_that_merely_match_the_link_url_style() {
  let mut style = MarkdownStyle::default();
  style.code = style.link_url;
  style.body = style.link_url;
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let lines = render_markdown("# `c` [d](https://x.dev/a)", 40, &style);
  assert_eq!(
    lines,
    vec![vec![
      Span::styled("c", style.heading),
      Span::styled(" ", style.heading),
      Span::styled("d", style.heading.add_modifier(Modifier::UNDERLINED)),
      Span::styled(" [https://x.dev/a]", style.link_url),
    ]]
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn paragraph_keeps_final_line_trailing_whitespace() {
  let style = MarkdownStyle::default();
  let rows = render_markdown("the story\ntail end ", 40, &style);
  let flat: Vec<String> = rows
    .iter()
    .map(|line| line.iter().map(|s| s.content.as_str()).collect())
    .collect();
  assert_eq!(flat, vec!["the story".to_string(), "tail end ".to_string()]);
  let joined = render_markdown("a\nb ", 40, &style);
  let last: String = joined[1].iter().map(|s| s.content.as_str()).collect();
  assert_eq!(last, "b ");
}

#[test]
fn paragraph_blank_lines_render_space_rows() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("a\n\nb", 40, &style);
  let flat: Vec<String> = lines
    .iter()
    .map(|line| line.iter().map(|s| s.content.as_str()).collect())
    .collect();
  assert_eq!(flat, vec!["a".to_string(), String::new(), "b".to_string()]);
}

#[test]
fn consecutive_blank_lines_render_one_space_row() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("a\n\n\n\nb", 40, &style);
  assert_eq!(lines.len(), 3);
  assert_eq!(lines[1].len(), 0);
}

#[test]
fn soft_breaks_render_one_row_per_line() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("one\ntwo", 40, &style);
  assert_eq!(lines.len(), 2);
  let joined: String = lines[0].iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "one");
  let joined: String = lines[1].iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "two");
}

#[test]
fn code_block_keeps_space_rows_around_it() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("para\n\n```rust\nfn a() {}\n```\n\nafter", 40, &style);
  let flat: Vec<String> = lines
    .iter()
    .map(|line| line.iter().map(|s| s.content.as_str()).collect())
    .collect();
  assert_eq!(
    flat,
    vec![
      "para".to_string(),
      String::new(),
      "  fn a() {}".to_string(),
      String::new(),
      "after".to_string(),
    ]
  );
}

#[test]
fn code_block_indented_no_borders() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("```rust\nfn main() {}\n```", 40, &style);
  assert_eq!(lines.len(), 1);
  assert_eq!(lines[0][0].content, "  ");
  assert_eq!(lines[0][1].content, "fn main() {}");
  let empty = render_markdown("```\n```", 40, &style);
  assert_eq!(empty.len(), 1);
  assert_eq!(empty[0][0].content, "  ");
}

#[test]
fn python_fence_renders_the_ts_token_colors() {
  let theme = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  );
  let style = MarkdownStyle::from_theme(&theme);
  let keyword = theme.fg_style(crate::preferences::theme::ThemeColor::SyntaxKeyword);
  let number = theme.fg_style(crate::preferences::theme::ThemeColor::SyntaxNumber);
  let string = theme.fg_style(crate::preferences::theme::ThemeColor::SyntaxString);
  let lines = render_markdown("```python\nx = 1\nflag = 'yes'\n```", 40, &style);
  assert_eq!(lines.len(), 2);
  assert_eq!(lines[0][0].content, "  ");
  assert_eq!(lines[0][1].content, "x = ");
  assert_eq!(lines[0][1].style, Style::default());
  assert_eq!(lines[0][2].content, "1");
  assert_eq!(lines[0][2].style, number);
  assert_eq!(lines[1][2].content, "'yes'");
  assert_eq!(lines[1][2].style, string);
  let keyword_lines = render_markdown("```python\nreturn x\n```", 40, &style);
  assert_eq!(keyword_lines[0][1].content, "return");
  assert_eq!(keyword_lines[0][1].style, keyword);
}

#[test]
fn python_fence_lang_matches_the_hljs_aliases() {
  let style = MarkdownStyle::default();
  for fence in ["py", "PYTHON", "ipython"] {
    let lines = render_markdown(&format!("```{fence}\nx = 'y'\n```"), 40, &style);
    assert!(
      lines[0].iter().any(|s| s.style != Style::default()),
      "{fence} must highlight"
    );
  }
  let uniform = render_markdown("```python foo=1\nx = 'y'\n```", 40, &style);
  assert!(uniform[0]
    .iter()
    .skip(1)
    .all(|s| s.style == style.code_block));
}

#[test]
fn quiet_style_renders_python_fences_uniform() {
  let style = MarkdownStyle {
    syntax: None,
    ..MarkdownStyle::default()
  };
  let lines = render_markdown("```python\nx = 1\n```", 40, &style);
  assert_eq!(lines.len(), 1);
  assert_eq!(lines[0][1].content, "x = 1");
  assert_eq!(lines[0][1].style, style.code_block);
}

#[test]
fn streaming_frames_cache_only_settled_blocks() {
  let style = MarkdownStyle::default();
  let mut cache = MarkdownBlockCache::default();
  render_markdown_tagged("alpha\n\nbe", 40, &style, "", &mut cache);
  let frame = render_markdown_tagged("alpha\n\nbeta", 40, &style, "", &mut cache);
  assert_eq!(frame, render_markdown("alpha\n\nbeta", 40, &style));
  let cached: Vec<_> = cache.0.into_values().collect();
  assert_eq!(cached, vec![render_markdown("alpha", 40, &style)]);
}

#[test]
fn block_cache_key_covers_every_render_input() {
  let theme = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  );
  let style = MarkdownStyle::from_theme(&theme);
  let mut cache = MarkdownBlockCache::default();
  for doc in [
    "- a\n- b\n\nend",
    "1. a\n2. b\n\nend",
    "3. a\n4. b\n\nend",
    "```python\nx = 1\n```\n\nend",
    "```json\nx = 1\n```\n\nend",
    "a\n# h",
    "a\n- h",
  ] {
    assert_eq!(
      render_markdown_tagged(doc, 40, &style, "", &mut cache),
      render_markdown(doc, 40, &style),
      "{doc:?}"
    );
  }
}

#[test]
fn python_fence_multiline_string_carries_across_rows() {
  let theme = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  );
  let style = MarkdownStyle::from_theme(&theme);
  let string = theme.fg_style(crate::preferences::theme::ThemeColor::SyntaxString);
  let lines = render_markdown("```python\ns = '''a\nb'''\n```", 40, &style);
  assert_eq!(lines.len(), 2);
  assert_eq!(lines[0][2].content, "'''a");
  assert_eq!(lines[0][2].style, string);
  assert_eq!(lines[1][1].content, "b'''");
  assert_eq!(lines[1][1].style, string);
}

#[test]
fn long_code_rows_wrap_at_the_width() {
  let style = MarkdownStyle::default();
  let code = (0..50)
    .map(|i| format!("f({i}, 'x')"))
    .collect::<Vec<_>>()
    .join(" ");
  for fence in ["```", "```python"] {
    let text = format!("intro\n\n{fence}\n{code}\n```\n\nafter");
    let rows: Vec<String> = render_markdown(&text, 40, &style)
      .iter()
      .map(|row| row.iter().map(|s| s.content.as_str()).collect())
      .collect();
    let code_rows = &rows[2..rows.len() - 2];
    assert!(
      code_rows[0].starts_with("  f(0,") && !code_rows[1].starts_with(' '),
      "{rows:?}"
    );
    assert!(code_rows.iter().all(|row| str_width(row) <= 40), "{rows:?}");
    assert_eq!(code_rows.concat().replace(' ', ""), code.replace(' ', ""));
  }
}

#[test]
fn list_render() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("- one\n- two", 40, &style);
  assert_eq!(lines.len(), 2);
  assert_eq!(lines[0][0].content, "- ");
  assert_eq!(lines[0][1].content, "one");
}

#[test]
fn inline_bold_code_link() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("a **b** `c` [d](http://e)", &style);
  let texts: Vec<&str> = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(texts, vec!["a ", "b", " ", "c", " ", "d", " [http://e]"]);
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn legacy_link_row_is_underlined_and_shows_the_url() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("see [docs](https://x.dev/a)", &style);
  let texts: Vec<String> = spans.iter().map(|s| s.content.clone()).collect();
  assert_eq!(
    texts,
    vec![
      "see ".to_string(),
      "docs".to_string(),
      " [https://x.dev/a]".to_string()
    ]
  );
  assert!(spans[1].style.add_modifier.contains(Modifier::UNDERLINED));
  assert_eq!(spans[1].style.fg, style.body.fg);
  assert_eq!(spans[2].style.fg, style.link_url.fg);
  let bare = render_inline("[https://x.dev](https://x.dev)", &style);
  let joined: String = bare.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "https://x.dev");
  let mail = render_inline("[a@b.dev](mailto:a@b.dev)", &style);
  let joined: String = mail.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "a@b.dev");
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn osc8_link_row_only_shows_the_clickable_label() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let spans = render_inline("see [docs](https://x.dev/a)", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "see {}docs{}",
      crate::render::hyperlinks::osc8_open("https://x.dev/a"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  assert!(
    spans[1].style.add_modifier.contains(Modifier::UNDERLINED),
    "the label underlines: {joined}"
  );
  assert_eq!(spans.len(), 2);
  assert_eq!(str_width(&joined), str_width("see docs"));
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn balanced_parens_in_a_link_destination_stay_intact() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let url = "https://en.wikipedia.org/wiki/Function_(mathematics)";
  let spans = render_inline(&format!("[math]({url})"), &style);
  assert_eq!(
    spans,
    vec![
      Span::styled("math", style.body.add_modifier(Modifier::UNDERLINED)),
      Span::styled(format!(" [{url}]"), style.link_url),
    ]
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let spans = render_inline(&format!("[math]({url})"), &style);
  assert_eq!(
    spans,
    vec![Span::styled(
      format!(
        "{}math{}",
        crate::render::hyperlinks::osc8_open(url),
        crate::render::hyperlinks::OSC8_CLOSE
      ),
      style.body.add_modifier(Modifier::UNDERLINED),
    ),]
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn escaped_parens_never_open_or_close_the_link_destination() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("[a](b\\(c)", &style);
  assert_eq!(
    spans,
    vec![
      Span::styled("a", style.body.add_modifier(Modifier::UNDERLINED)),
      Span::styled(" [b\\(c]", style.link_url),
    ]
  );
  let plain = render_inline("[a](b\\)", &style);
  assert_eq!(plain.len(), 1);
  assert_eq!(plain[0].content, "[a](b\\)");
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn the_url_bracket_scrubs_terminal_control_bytes() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let url = "https://x.dev/\u{1b}]52;c;base64";
  let spans = render_inline(&format!("[a]({url})"), &style);
  assert_eq!(
    spans[0].content,
    "\x1b]8;;https://x.dev/%1B]52;c;base64\x1b\\a\x1b]8;;\x1b\\"
  );
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let spans = render_inline(&format!("[a]({url})"), &style);
  let bracket = spans.last().expect("bracket span");
  assert_eq!(bracket.content, " [https://x.dev/%1B]52;c;base64]");
  let www = render_inline("www.x.dev/\u{1b}]52;c=base64", &style);
  let bracket = www.last().expect("bracket span");
  assert_eq!(bracket.content, " [http://www.x.dev/%1B]52;c=base64]");
  assert!(
    !bracket.content.contains('\u{1b}'),
    "no raw escape byte in the visible bracket"
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn link_url_bracket_wraps_like_text() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let text = "see [docs](https://x.dev/a) tail";
  let rows = render_markdown(text, 18, &style);
  let visible: Vec<String> = rows
    .iter()
    .map(|l| {
      l.iter()
        .map(|s| crate::render::hyperlinks::strip_osc8_content(&s.content))
        .collect::<String>()
    })
    .collect();
  assert_eq!(
    visible,
    vec![
      "see docs".to_string(),
      "[https://x.dev/a]".to_string(),
      "tail".to_string()
    ],
    "the bracket wraps like normal text"
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn palette_labels_keep_their_own_targets_on_every_terminal_row() {
  use crate::render::hyperlinks::{frame_link_ranges, set_hyperlinks_override, strip_osc8_content};

  let base = "https://server.example.test:5173/create#v%3D1%26p%3D";
  let palettes = format!("{base}c8b9df%3ALilac%26p%3Dc8bde4%3AMist%26p%3Dbeb3da%3AStill%2BViolet%26p%3Db3a9ce%3ADusk%26active%3D2%26compare%3D26193f%26surface%3Dui");
  let night = format!("{base}26193f%3ANight%26compare%3Dbeb3da%26surface%3Dui");
  let md = format!("[Open the four Empero palettes]({palettes}) · [Night variant]({night})");
  set_hyperlinks_override(Some(true));
  for width in [48, 16, 6] {
    let rows = render_markdown(&md, width, &MarkdownStyle::default());
    let mut visible = String::new();
    let mut linked = [String::new(), String::new()];
    for row in &rows {
      let raw: String = row.iter().map(|s| s.content.as_str()).collect();
      let text = strip_osc8_content(&raw);
      assert!(str_width(&text) <= width);
      visible.push_str(&text);
      assert_eq!(
        raw.matches("\x1b]8;;").count(),
        2 * raw.matches(crate::render::hyperlinks::OSC8_CLOSE).count()
      );
      for range in frame_link_ranges(std::slice::from_ref(row)) {
        let index = usize::from(range.url == night);
        assert_eq!(range.url, [&palettes, &night][index].as_str());
        linked[index].extend(text.chars().take(range.end_col).skip(range.start_col));
      }
    }
    if width == 48 {
      assert_eq!(rows.len(), 1);
      assert_eq!(visible, "Open the four Empero palettes · Night variant");
    }
    assert_eq!(linked[0].replace(' ', ""), "OpenthefourEmperopalettes");
    assert_eq!(linked[1].replace(' ', ""), "Nightvariant");
  }
  set_hyperlinks_override(None);
}

#[test]
fn long_destination_only_wraps_when_the_terminal_needs_plain_text() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let url = format!("https://x.dev/{}", "a".repeat(40));
  let rows = render_markdown(&format!("[docs]({url})"), 12, &style);
  assert_eq!(rows.len(), 1);
  for row in &rows {
    let joined: String = row.iter().map(|s| s.content.as_str()).collect();
    assert!(str_width(&joined) <= 12, "row over the width: {joined:?}");
  }
  let ranges = crate::render::hyperlinks::frame_link_ranges(&rows);
  assert_eq!(ranges.len(), 1, "one clickable region: {ranges:?}");
  assert_eq!(ranges[0].row, 0);
  assert_eq!(ranges[0].start_col, 0);
  assert_eq!(ranges[0].end_col, str_width("docs"));
  assert_eq!(ranges[0].url, url);
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let rows = render_markdown(&format!("[docs]({url})"), 12, &style);
  assert!(rows.len() >= 4);
  assert!(rows
    .iter()
    .all(|row| crate::render::width::line_width(row) <= 12));
  let visible: String = rows
    .iter()
    .flat_map(|l| l.iter())
    .map(|s| crate::render::hyperlinks::strip_osc8_content(&s.content))
    .collect();
  assert_eq!(visible, format!("docs[{url}]"));
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn bare_url_autolinks_osc8() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let spans = render_inline("see https://x.dev/a?b=1 now", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "see {}https://x.dev/a?b=1{} now",
      crate::render::hyperlinks::osc8_open("https://x.dev/a?b=1"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  assert_eq!(str_width(&joined), str_width("see https://x.dev/a?b=1 now"));
  assert!(!joined.contains(" ["), "no bracket on a bare url: {joined}");
  assert!(
    spans[1].style.add_modifier.contains(Modifier::UNDERLINED),
    "the bare autolink label underlines: {joined}"
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn bare_url_autolink_trims_trailing_punctuation() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("go to https://x.dev/pull/182. now", &style);
  let texts: Vec<&str> = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(texts, vec!["go to ", "https://x.dev/pull/182", ". now"]);
  let spans = render_inline("(see https://x.dev/a(b)) ok", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "(see https://x.dev/a(b)) ok");
  let spans = render_inline("(visit https://x.dev/page, thanks)", &style);
  let texts: Vec<&str> = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(texts, vec!["(visit ", "https://x.dev/page", ", thanks)"]);
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn bare_url_autolink_forms() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let joined = |md: &str| -> String {
    render_inline(md, &style)
      .iter()
      .map(|s| s.content.as_str())
      .collect()
  };
  assert_eq!(joined("ftp://files.x.io/x"), "ftp://files.x.io/x");
  assert_eq!(joined("HTTPS://UPPER.COM/PATH"), "HTTPS://UPPER.COM/PATH");
  assert_eq!(
    joined("midhttps://word.com/break"),
    "midhttps://word.com/break"
  );
  assert_eq!(joined("https://x.dev/a&#39;b"), "https://x.dev/a&#39;b");
  assert_eq!(joined("[https://x.dev](https://x.dev)"), "https://x.dev");
  assert_eq!(
    joined("https://x.dev, and https://y.dev; done"),
    "https://x.dev, and https://y.dev; done"
  );
  assert_eq!(
    joined("not an email: @host, a@b, x@y.z"),
    "not an email: @host, a@b, x@y.z"
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn www_autolink_gains_scheme_without_duplicating_a_clickable_address() {
  let style = MarkdownStyle::default();
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let spans = render_inline("www.example.com/path", &style);
  let texts: Vec<&str> = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    texts,
    vec!["www.example.com/path", " [http://www.example.com/path]"]
  );
  assert!(
    spans[0].style.add_modifier.contains(Modifier::UNDERLINED),
    "the legacy autolink label underlines"
  );
  assert_eq!(spans[1].style.fg, style.link_url.fg);
  crate::render::hyperlinks::set_hyperlinks_override(None);
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let spans = render_inline("www.example.com/path", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "{}www.example.com/path{}",
      crate::render::hyperlinks::osc8_open("http://www.example.com/path"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  assert!(
    spans[0].style.add_modifier.contains(Modifier::UNDERLINED),
    "the OSC 8 autolink label underlines"
  );
  assert_eq!(spans.len(), 1);
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn email_autolinks_with_mailto_href() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("mail foo.bar+baz@example.com ok", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "mail foo.bar+baz@example.com ok");
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let spans = render_inline("mail foo@example.com ok", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "mail {}foo@example.com{} ok",
      crate::render::hyperlinks::osc8_open("mailto:foo@example.com"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn angle_autolinks_become_links() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let spans = render_inline("x <https://angle.dev/a> y", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "x {}https://angle.dev/a{} y",
      crate::render::hyperlinks::osc8_open("https://angle.dev/a"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  let spans = render_inline("<foo.bar@example.org>", &style);
  let joined: String = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    joined,
    format!(
      "{}foo.bar@example.org{}",
      crate::render::hyperlinks::osc8_open("mailto:foo.bar@example.org"),
      crate::render::hyperlinks::OSC8_CLOSE
    )
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn bare_url_is_not_autolinked_inside_a_link_label() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(false));
  let style = MarkdownStyle::default();
  let spans = render_inline("[see https://in.dev/x](https://out.dev/y)", &style);
  let texts: Vec<&str> = spans.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(texts, vec!["see https://in.dev/x", " [https://out.dev/y]"]);
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn angle_autolink_inside_link_label_yields_the_terminal_ranges() {
  crate::render::hyperlinks::set_hyperlinks_override(Some(true));
  let style = MarkdownStyle::default();
  let spans = render_inline("[pre <https://inner.dev> post](https://outer.dev)", &style);
  let ranges = crate::render::hyperlinks::frame_link_ranges(&[spans]);
  assert_eq!(
    ranges,
    vec![
      crate::render::hyperlinks::LinkRange {
        row: 0,
        start_col: 0,
        end_col: 4,
        url: "https://outer.dev/".to_string(),
      },
      crate::render::hyperlinks::LinkRange {
        row: 0,
        start_col: 4,
        end_col: 21,
        url: "https://inner.dev/".to_string(),
      },
    ]
  );
  crate::render::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn table_block_renders_boxed_rows() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("| a | b |\n| --- | --- |\n| 1 | 2 |\n\nafter", 40, &style);
  let flat: Vec<String> = lines
    .iter()
    .map(|line| line.iter().map(|s| s.content.as_str()).collect())
    .collect();
  assert_eq!(
    flat,
    vec![
      "+---+---+".to_string(),
      "| a | b |".to_string(),
      "+---+---+".to_string(),
      "| 1 | 2 |".to_string(),
      "+---+---+".to_string(),
      String::new(),
      "after".to_string(),
    ]
  );
}

#[test]
fn styled_span_boundaries_keep_their_spaces() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("**Hello.** I can render", 80, &style);
  let joined: String = lines[0].iter().map(|s| s.content.as_str()).collect();
  assert_eq!(joined, "Hello. I can render");
  let spans = render_inline("a **b**   c", &style);
  let wrapped = wrap_spans_to_text(&spans, 40);
  assert_eq!(wrapped, "a b   c");
}

fn wrap_spans_to_text(spans: &[Span], width: usize) -> String {
  let mut lines: Vec<Line> = Vec::new();
  wrap_spans(spans, width, Style::default(), &mut lines);
  lines
    .iter()
    .flat_map(|l| l.iter().map(|s| s.content.as_str()))
    .collect()
}

#[test]
fn wrapping() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("word ".repeat(10).trim(), 20, &style);
  assert!(lines.len() >= 3);
  for l in &lines {
    let w: usize = l.iter().map(|s| str_width(&s.content)).sum();
    assert!(w <= 20, "line too wide: {w}");
  }
}

#[test]
fn quote_block() {
  let style = MarkdownStyle::default();
  let lines = render_markdown("> wisdom", 40, &style);
  assert_eq!(lines[0][0].content, "| ");
  assert_eq!(lines[0][1].content, "wisdom");
}
