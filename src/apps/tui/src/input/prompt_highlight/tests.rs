use super::*;
use crate::preferences::theme::ColorMode;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn dim() -> Style {
  theme().fg_style(ThemeColor::Dim)
}

fn accent() -> Style {
  theme().fg_style(ThemeColor::Accent)
}

fn success() -> Style {
  theme().fg_style(ThemeColor::Success)
}

fn md_link() -> Style {
  theme().fg_style(ThemeColor::MdLink)
}

fn spans(line: &Line) -> Vec<(String, Style)> {
  line
    .iter()
    .map(|span| (span.content.clone(), span.style))
    .collect()
}

#[test]
fn arg_tokens_cover_paths_flags_and_separators() {
  let tokens = find_arg_tokens("fix @Cargo.toml --quiet now", 0, false);
  assert_eq!(
    tokens,
    vec![
      ArgTokenSpan {
        start: 4,
        end: 15,
        color: ThemeColor::Success
      },
      ArgTokenSpan {
        start: 16,
        end: 23,
        color: ThemeColor::MdLink
      },
    ]
  );
  // A bare `--` only highlights with the separator pattern.
  assert_eq!(find_arg_tokens("x -- y", 0, false).len(), 0);
  assert_eq!(
    find_arg_tokens("x -- y", 0, true),
    vec![ArgTokenSpan {
      start: 2,
      end: 4,
      color: ThemeColor::MdLink
    }]
  );
  // Quoted @-paths keep their spaces.
  assert_eq!(
    find_arg_tokens(r#"a @"my file" b"#, 0, false),
    vec![ArgTokenSpan {
      start: 2,
      end: 12,
      color: ThemeColor::Success
    }]
  );
  // An unterminated quote falls back to the bare-path form.
  assert_eq!(
    find_arg_tokens(r#"a @"open b"#, 0, false),
    vec![ArgTokenSpan {
      start: 2,
      end: 8,
      color: ThemeColor::Success
    }]
  );
  // A backslash escape can carry a non-space char; the token stops at
  // the first whitespace either way.
  assert_eq!(
    find_arg_tokens(r"a @pa\th b", 0, false),
    vec![ArgTokenSpan {
      start: 2,
      end: 8,
      color: ThemeColor::Success
    }]
  );
}

#[test]
fn arg_tokens_need_a_whitespace_boundary() {
  assert_eq!(find_arg_tokens("a@b", 0, false).len(), 0);
  assert_eq!(
    find_arg_tokens("a @b", 0, false),
    vec![ArgTokenSpan {
      start: 2,
      end: 4,
      color: ThemeColor::Success
    }]
  );
  // A token starting before `from_index` is skipped even with a
  // boundary (TS filters matches that start early).
  assert_eq!(find_arg_tokens("@a --b", 2, false).len(), 1);
  assert_eq!(
    find_arg_tokens("@a --b", 2, false)[0].start,
    3,
    "the early @-token is skipped, the flag still highlights"
  );
}

/// A pasted prompt costs core work only where a token can lie: a 2 MB
/// line without `@` or `--` gives the core nothing to read, and of a
/// mixed text the core reads only each token line's rest from its first
/// `@` or `--`.
#[test]
fn arg_tokens_ask_the_core_only_about_token_lines() {
  let paste = "alpha12 beta-33 gamma ".repeat(100_000);
  assert_eq!(token_windows(&paste), Vec::new());
  assert_eq!(find_arg_tokens(&paste, 0, true), Vec::new());

  let text = format!("{paste}\n前 see @a.rs now\n\nx -- y\ntail");
  let second = (paste.len() + 1, paste.chars().count() + 1);
  let fourth = (
    second.0 + "前 see @a.rs now\n\n".len(),
    second.1 + "前 see @a.rs now\n\n".chars().count(),
  );
  assert_eq!(
    token_windows(&text),
    vec![
      TokenWindow {
        byte: second.0 + "前 see ".len(),
        char: second.1 + "前 see ".chars().count(),
        text: "@a.rs now",
      },
      TokenWindow {
        byte: fourth.0 + 2,
        char: fourth.1 + 2,
        text: "-- y",
      },
    ]
  );
}

/// The fits read line by line are the fits of the whole text: tokens on
/// later lines, a quoted path over spaces hiding an `@` inside it, a
/// separator at a line end, CR line ends, wide chars before a token, a
/// backslash before a line feed, and `from_index` past a line.
#[test]
fn arg_tokens_by_line_match_the_whole_text_reading() {
  let texts = [
    "",
    "\n\n",
    "fix @Cargo.toml --quiet now\nthen @src/lib.rs -- x --\n--\n@",
    "a@\"x @b\" @c\nq @\"open --flag\n--v2-x\t@d|e",
    "前 @路径 --flag\r\n后@x @y\r\n-- \r\n",
    "@a\\\n@b\\ c --\n",
  ];
  for text in texts {
    for (shape, include_bare_separator) in [
      (ArgTokenShape::Plain, false),
      (ArgTokenShape::WithSeparator, true),
    ] {
      for from_index in [0, 5, 30] {
        let whole: Vec<ArgTokenSpan> = shape
          .char_spans(text)
          .into_iter()
          .filter(|&(start, _)| {
            start >= from_index && has_token_boundary(text, byte_at_char(text, start))
          })
          .map(|(start, end)| ArgTokenSpan {
            start,
            end,
            color: token_color(char_slice(text, start, end)),
          })
          .collect();
        assert_eq!(
          find_arg_tokens(text, from_index, include_bare_separator),
          whole,
          "{text:?} from {from_index}"
        );
      }
    }
  }
}

#[test]
fn plain_previews_render_dim_with_colored_tokens() {
  let line = style_queued_message_preview(&theme(), "fix @Cargo.toml --quiet", "Follow-up");
  assert_eq!(
    spans(&line),
    vec![
      ("Follow-up: fix ".to_string(), dim()),
      ("@Cargo.toml".to_string(), success()),
      (" ".to_string(), dim()),
      ("--quiet".to_string(), md_link()),
    ]
  );
}

#[test]
fn slash_previews_render_the_command_segment_in_accent() {
  let line = style_queued_message_preview(&theme(), "/new @docs/plan.md --draft", "Steering");
  assert_eq!(
    spans(&line),
    vec![
      ("Steering: ".to_string(), dim()),
      ("/new".to_string(), accent()),
      (" ".to_string(), dim()),
      ("@docs/plan.md".to_string(), success()),
      (" ".to_string(), dim()),
      ("--draft".to_string(), md_link()),
    ]
  );
  // Aliases highlight with their typed name.
  let line = style_queued_message_preview(&theme(), "/clear now", "Follow-up");
  assert_eq!(
    spans(&line),
    vec![
      ("Follow-up: ".to_string(), dim()),
      ("/clear".to_string(), accent()),
      (" now".to_string(), dim()),
    ]
  );
  // Argument-taking commands highlight a bare separator; others do not.
  let line = style_queued_message_preview(&theme(), "/new x -- y", "Steering");
  assert!(spans(&line)
    .iter()
    .any(|(text, style)| { text == "--" && *style == md_link() }));
  let line = style_queued_message_preview(&theme(), "/hotkeys x -- y", "Steering");
  assert!(
    !spans(&line).iter().any(|(text, _)| text == "--"),
    "a no-argument command does not get the separator pattern"
  );
}

#[test]
fn unrecognized_commands_render_uniformly_dim() {
  let line = style_queued_message_preview(&theme(), "/definitely-not-builtin x", "Steering");
  assert_eq!(
    spans(&line),
    vec![("Steering: /definitely-not-builtin x".to_string(), dim())]
  );
  // Argument tokens keep their own color after the dim label.
  let line = style_queued_message_preview(&theme(), "run @check", "Steering");
  assert_eq!(
    spans(&line),
    vec![
      ("Steering: run ".to_string(), dim()),
      ("@check".to_string(), success()),
    ]
  );
}

#[test]
fn leading_slash_command_parses_the_ts_shape() {
  // TS `parseSlashCommand`: the slash at char 0, a non-empty
  // non-whitespace name, trimmed args.
  assert_eq!(
    leading_slash_command("/new foo bar"),
    Some(("new", "foo bar"))
  );
  assert_eq!(leading_slash_command("/new"), Some(("new", "")));
  // No leading slash, an empty name, or a mid-text slash: no command.
  assert_eq!(leading_slash_command("new"), None);
  assert_eq!(leading_slash_command("/ foo"), None);
  assert_eq!(leading_slash_command("/"), None);
  assert_eq!(leading_slash_command("a /new"), None);
}

#[test]
fn user_message_command_span_needs_a_recognized_builtin() {
  // The accent span covers the leading `/name` only for recognized
  // builtins; a bare `--` separator rides argument-taking commands.
  assert_eq!(user_message_command_span("/hotkeys"), (8, false));
  assert_eq!(
    user_message_command_span("/new draft @docs -- x"),
    (4, true)
  );
  // `/clear` stays the no-argument alias even though `/new` takes one.
  assert_eq!(user_message_command_span("/clear"), (6, false));
  // Unknown names and plain prompts mask no command segment.
  assert_eq!(user_message_command_span("/nope x"), (0, false));
  assert_eq!(user_message_command_span("fix @Cargo.toml"), (0, false));
}

#[test]
fn slash_command_source_spans_cover_the_ts_echo_shape() {
  // TS `styleSlashCommandText`: accent on the leading `/name` (the
  // typed name, recognized or not) plus the rest's argument tokens.
  assert_eq!(
    slash_command_source_spans("/compact fix @Cargo.toml --quiet"),
    vec![
      SourceSpan {
        start: 0,
        end: 8,
        color: ThemeColor::Accent
      },
      SourceSpan {
        start: 13,
        end: 24,
        color: ThemeColor::Success
      },
      SourceSpan {
        start: 25,
        end: 32,
        color: ThemeColor::MdLink
      },
    ]
  );
  assert_eq!(
    slash_command_source_spans("plain text"),
    vec![SourceSpan {
      start: 0,
      end: 10,
      color: ThemeColor::Accent
    }]
  );
  assert_eq!(
    slash_command_source_spans("/new x -- y")[1],
    SourceSpan {
      start: 7,
      end: 9,
      color: ThemeColor::MdLink
    }
  );
  assert_eq!(
    slash_command_source_spans("/nope x -- y"),
    vec![SourceSpan {
      start: 0,
      end: 5,
      color: ThemeColor::Accent
    }]
  );
}

#[test]
fn mask_replaces_token_graphemes_with_same_width_placeholders() {
  let mask = PromptTokenMask::new("fix @Cargo.toml now", 0, false);
  // The plain text is untouched; the token's graphemes map to
  // consecutive private-use base chars.
  assert_eq!(mask.text, "fix \u{E000}\u{E001}\u{E002}\u{E003}\u{E004}\u{E005}\u{E006}\u{E007}\u{E008}\u{E009}\u{E00A} now");
  // A wide grapheme pads its placeholder with the extra-width char
  // per extra column: "@" spans one column, "\u{65E5}" spans two.
  let mask = PromptTokenMask::new("@\u{65E5}", 0, false);
  assert_eq!(mask.text, "\u{E000}\u{E001}\u{FF9E}");
  assert_eq!(
    crate::render::width::str_width(&mask.text),
    crate::render::width::str_width("@\u{65E5}"),
    "the placeholder keeps the grapheme's width for the layout"
  );
  // Zero-width graphemes stay literal.
  let mask = PromptTokenMask::new("@a\u{200B}b", 0, false);
  assert_eq!(mask.text, "\u{E000}\u{E001}\u{200B}\u{E002}");
  // Tabs expand before masking (a masked raw tab would restore into a
  // three-column layout).
  let mask = PromptTokenMask::new("a\t@b", 0, false);
  assert_eq!(mask.text, "a   \u{E000}\u{E001}");
  // The command span masks in accent first.
  let mask = PromptTokenMask::new("/hotkeys", 8, false);
  assert_eq!(
    mask.text,
    "\u{E000}\u{E001}\u{E002}\u{E003}\u{E004}\u{E005}\u{E006}\u{E007}"
  );
}

#[test]
fn mask_restore_recolors_placeholders_in_place() {
  let theme = theme();
  let mask = PromptTokenMask::new("fix @Cargo.toml now", 0, false);
  let line: Line = vec![
    Span::styled("fix ".to_string(), Style::default()),
    Span::styled("\u{E000}\u{E001}".to_string(), Style::default()),
    Span::styled(" now".to_string(), Style::default()),
  ];
  let restored = mask.restore_line(&theme, &line);
  assert_eq!(
    restored
      .iter()
      .map(|s| (s.content.clone(), s.style))
      .collect::<Vec<_>>(),
    vec![
      ("fix ".to_string(), Style::default()),
      ("@C".to_string(), theme.fg_style(ThemeColor::Success)),
      (" now".to_string(), Style::default()),
    ]
  );
  // Adjacent placeholders of one color restore as their graphemes;
  // a literal mask-range char (unmasked source) stays untouched.
  let mask = PromptTokenMask::new("plain \u{E123} text", 0, false);
  let line: Line = vec![Span::raw("plain \u{E123} text")];
  let restored = mask.restore_line(&theme, &line);
  assert_eq!(
    restored
      .iter()
      .map(|s| s.content.clone())
      .collect::<Vec<_>>(),
    vec!["plain \u{E123} text".to_string()]
  );
}

#[test]
fn command_token_matches_leading_slash_runs() {
  assert_eq!(
    command_token("  /new foo"),
    Some(CommandToken {
      start: 2,
      end: 6,
      name: "new".to_string()
    })
  );
  assert_eq!(
    command_token("/x"),
    Some(CommandToken {
      start: 0,
      end: 2,
      name: "x".to_string()
    })
  );
  assert_eq!(command_token("a /new"), None);
  assert_eq!(command_token("see a/b/c"), None);
  assert_eq!(command_token("/"), None);
  assert_eq!(command_token("  / foo"), None);
}

#[test]
fn editor_highlights_clip_to_the_chunk() {
  let source = "/new @docs/plan.md --draft";
  let spans = find_arg_tokens(source, 0, true);
  // A chunk starting after the @-token: only the flag token
  // intersects, at its clipped offset.
  let chunk = " --draft";
  let highlights = editor_chunk_highlights(chunk, &spans, 18, None, None);
  assert_eq!(
    highlights,
    vec![(1, 8, ThemeColor::MdLink)],
    "the @-token ends at the chunk start and is skipped; the flag clips in"
  );
  let source = "/model @a.rs --flag";
  let command = command_token(source).unwrap();
  let spans = find_arg_tokens(source, 0, false);
  let highlights = editor_chunk_highlights(source, &spans, 0, Some(&command), Some(7));
  assert_eq!(
    highlights,
    vec![
      (7, 12, ThemeColor::Success),
      (13, 19, ThemeColor::MdLink),
      (0, 6, ThemeColor::Accent)
    ]
  );
  // The cursor inside the token suppresses it entirely.
  let highlights = editor_chunk_highlights("/model", &[], 0, Some(&command), Some(3));
  assert_eq!(highlights.len(), 0);
  // An unknown command never highlights.
  let command = command_token("/nope").unwrap();
  assert_eq!(
    editor_chunk_highlights("/nope", &[], 0, Some(&command), None).len(),
    0
  );
}

/// A selection range renders reversed-video, clipped to the chunk, and
/// the cursor cell keeps its reverse on top of it.
#[test]
fn editor_text_spans_render_the_selection_reversed() {
  let styled = editor_text_spans(
    &theme(),
    "hello world",
    &[],
    Some((0, 5)),
    Some(7),
    Style::default(),
  );
  let reversed: Vec<(String, bool)> = styled
    .iter()
    .map(|span| {
      (
        span.content.clone(),
        span.style.add_modifier.contains(Modifier::REVERSED),
      )
    })
    .collect();
  assert_eq!(
    reversed,
    vec![
      ("hello".to_string(), true),
      (" w".to_string(), false),
      ("o".to_string(), true),
      ("rld".to_string(), false),
    ]
  );
  // A selection fully past the chunk clips away entirely.
  let none = editor_text_spans(&theme(), "hi", &[], Some((9, 12)), None, Style::default());
  assert!(none.len() == 1 && !none[0].style.add_modifier.contains(Modifier::REVERSED));
}

#[test]
fn editor_text_spans_carry_the_cursor_reverse() {
  let theme = theme();
  let bg = Style::default();
  // Cursor inside an accent token: the reversed cell carries accent.
  let styled = editor_text_spans(
    &theme,
    "/new",
    &[(0, 4, ThemeColor::Accent)],
    None,
    Some(2),
    bg,
  );
  assert_eq!(
    styled
      .iter()
      .map(|span| (span.content.clone(), span.style))
      .collect::<Vec<_>>(),
    vec![
      ("/n".to_string(), accent()),
      ("e".to_string(), accent().add_modifier(Modifier::REVERSED)),
      ("w".to_string(), accent()),
    ]
  );
  // Cursor at the end: the appended reversed space stays default.
  let styled = editor_text_spans(
    &theme,
    "/new",
    &[(0, 4, ThemeColor::Accent)],
    None,
    Some(4),
    bg,
  );
  assert_eq!(
    styled
      .iter()
      .map(|span| (span.content.clone(), span.style))
      .collect::<Vec<_>>(),
    vec![
      ("/new".to_string(), accent()),
      (" ".to_string(), bg.add_modifier(Modifier::REVERSED)),
    ]
  );
  // No highlights: a single plain run, cursor reversed over its char.
  let styled = editor_text_spans(&theme, "hello", &[], None, Some(2), bg);
  assert_eq!(
    styled
      .iter()
      .map(|span| (span.content.clone(), span.style))
      .collect::<Vec<_>>(),
    vec![
      ("he".to_string(), bg),
      ("l".to_string(), bg.add_modifier(Modifier::REVERSED)),
      ("lo".to_string(), bg),
    ]
  );
}
