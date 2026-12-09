//! The chat unit battery: the detail cycle, the user/assistant row
//! geometry, the thinking blocks, the loader/retry rows, and the width math.
use super::*;
use crate::osc133::RowMarkers;
use crate::theme::{ColorMode, Theme, ThemeColor};

fn theme() -> Theme {
    Theme::builtin("forge", ColorMode::TrueColor)
}

#[test]
fn backup_switch_loader_renders_the_failover_message() {
    // TS reason "backup": no countdown -- the switch re-issues
    // immediately on the backup provider.
    let retry = RetryState {
        attempt: 3,
        max_attempts: Some(5),
        ends_at: std::time::Instant::now(),
        error_message: "Connection failed".to_string(),
        reason: RetryStartReason::Backup {
            backup_model: "local-backup/mock-1".to_string(),
        },
    };
    let rows = render_retry(&retry, 0, 0, &theme(), 60);
    let text = rows[1]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    assert!(
        text.contains(
            "Primary model unavailable (Connection failed) -- retrying on backup model local-backup/mock-1..."
        ),
        "got: {text}"
    );
}

#[test]
fn retry_loader_renders_countdown() {
    let retry = RetryState {
        attempt: 1,
        max_attempts: Some(2),
        ends_at: std::time::Instant::now() + std::time::Duration::from_millis(1500),
        error_message: "provider down".to_string(),
        reason: RetryStartReason::Quick,
    };
    let rows = render_retry(&retry, 0, 0, &theme(), 60);
    let text = rows[1]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    // The quick-retry line names the error too (the one line the
    // chat shows while the episode runs, updated in place).
    assert!(
        text.contains("provider down -- retrying (1/2) in 1s..."),
        "got: {text}"
    );
}

/// TS `retryLoader` wraps the same `Loader` with muted spinner and
/// message color fns: the muted pen colors the spinner, and the gap
/// to the label resets to default fg.
#[test]
fn retry_loader_spans_carry_the_ts_sgr_boundaries() {
    let retry = RetryState {
        attempt: 1,
        max_attempts: Some(2),
        ends_at: std::time::Instant::now() + std::time::Duration::from_millis(1500),
        error_message: "provider down".to_string(),
        reason: RetryStartReason::Quick,
    };
    let t = theme();
    let muted = t.fg_style(ThemeColor::Muted);
    let rows = render_retry(&retry, 0, 0, &t, 60);
    assert_eq!(
        rows[1][..4],
        [
            Span::styled(" ", Style::default()),
            Span::styled(crate::glyphs::SPINNER[0], muted),
            Span::raw(" "),
            Span::styled("0s - provider down -- retrying (1/2) in 1s...", muted),
        ]
    );
}

#[test]
fn detail_cycle_visits_all_three_levels() {
    // TS `toggleToolOutputExpansion`: overview -> details -> all -> overview.
    let mut detail = Detail::Overview;
    assert!(!detail.show_thinking());
    assert!(!detail.tool_output_expanded());
    detail = detail.next();
    assert_eq!(detail, Detail::Details);
    assert!(detail.show_thinking());
    assert!(!detail.tool_output_expanded());
    detail = detail.next();
    assert_eq!(detail, Detail::All);
    assert!(detail.show_thinking());
    assert!(detail.tool_output_expanded());
    detail = detail.next();
    assert_eq!(detail, Detail::Overview);
}

#[test]
fn detail_wire_names_round_trip_with_the_startup_fallback() {
    // TS #2709: the Ctrl+O level persists as the `chatDetail` wire
    // string and reads back; anything unknown is the startup level
    // (the collapse mode, operator directive 2026-09-28).
    for detail in [Detail::Overview, Detail::Details, Detail::All] {
        assert_eq!(Detail::from_wire_name(detail.wire_name()), detail);
    }
    assert_eq!(Detail::from_wire_name(""), Detail::Overview);
    assert_eq!(Detail::from_wire_name("verbose"), Detail::Overview);
}

/// The user block's rows with the zone-marker spans stripped.
fn user_rows(text: &str, width: usize) -> Vec<Line> {
    render_user_block(text, &theme(), "  ", width)
        .into_iter()
        .map(|mut row| {
            crate::osc133::strip(&mut row);
            row
        })
        .collect()
}

#[test]
fn user_block_renders_its_lines_without_padding_rows() {
    let rows = user_rows("Run a quick check.", 60);
    let text: Vec<String> = rows
        .iter()
        .map(|row| row.iter().map(|s| s.content.as_str()).collect())
        .collect();
    assert_eq!(text, [format!(" > Run a quick check.{}", " ".repeat(39))]);
}

/// The user block's styling tiers: the row background, the
/// `userMessageText` body, and the prompt-highlight token colors.
fn user_block_styles() -> (Style, Style, Style, Style, Style) {
    let theme = theme();
    let bg = theme.bg_style(ThemeBg::UserMessageBg);
    let body = theme.fg_style(ThemeColor::UserMessageText);
    let on_bg = |fg: Style| bg.patch(fg);
    (
        bg,
        on_bg(body),
        on_bg(theme.fg_style(ThemeColor::Accent)),
        on_bg(theme.fg_style(ThemeColor::Success)),
        on_bg(theme.fg_style(ThemeColor::MdLink)),
    )
}

/// One row's runs with adjacent same-style spans merged: the
/// markdown renderer splits words and the restore keeps token runs,
/// so the styled runs -- not the span segmentation -- are the contract.
fn row_runs(row: &Line) -> Vec<(String, Style)> {
    let mut runs: Vec<(String, Style)> = Vec::new();
    for span in row {
        if let Some((text, style)) = runs.last_mut() {
            if *style == span.style {
                text.push_str(&span.content);
                continue;
            }
        }
        runs.push((span.content.clone(), span.style));
    }
    runs
}

#[test]
fn user_block_keeps_the_link_affordance() {
    // A markdown link in the user block: the label underlines over the
    // user-message color, the URL bracket keeps the dim link slot, and
    // the OSC 8 wrap rides the label -- all on the block background.
    crate::hyperlinks::set_hyperlinks_override(Some(true));
    let (bg, body, accent, _, _) = user_block_styles();
    let link_url = bg.patch(theme().fg_style(ThemeColor::MdLinkUrl));
    let rows = user_rows("see [docs](https://x.dev/a)", 60);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        row_runs(&rows[0]),
        vec![
            (" ".to_string(), bg),
            (">".to_string(), accent),
            (" ".to_string(), bg),
            ("see ".to_string(), body),
            (
                format!(
                    "{}docs{}",
                    crate::hyperlinks::osc8_open("https://x.dev/a"),
                    crate::hyperlinks::OSC8_CLOSE
                ),
                body.add_modifier(crate::style::Modifier::UNDERLINED)
            ),
            (" [https://x.dev/a]".to_string(), link_url),
            (" ".repeat(60 - 29), bg),
        ]
    );
    crate::hyperlinks::set_hyperlinks_override(None);
}

#[test]
fn user_block_highlights_argument_tokens() {
    // TS `PromptTokenMask`: the argument tokens render in their own
    // colors inside the `userMessageText` body.
    let (bg, body, accent, success, md_link) = user_block_styles();
    let rows = user_rows("fix @Cargo.toml --quiet now", 60);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        row_runs(&rows[0]),
        vec![
            (" ".to_string(), bg),
            (">".to_string(), accent),
            (" ".to_string(), bg),
            ("fix ".to_string(), body),
            ("@Cargo.toml".to_string(), success),
            (" ".to_string(), body),
            ("--quiet".to_string(), md_link),
            (" now".to_string(), body),
            (" ".repeat(60 - 3 - 27), bg),
        ]
    );
}

#[test]
fn user_block_accents_a_recognized_leading_command() {
    // TS `UserMessageComponent`: a leading `/name` naming a recognized
    // command masks in accent over the whole command segment; an
    // unrecognized one renders like any other text.
    let (bg, body, accent, _, _) = user_block_styles();
    let rows = user_rows("/hotkeys", 40);
    assert_eq!(
        row_runs(&rows[0]),
        vec![
            (" ".to_string(), bg),
            (">".to_string(), accent),
            (" ".to_string(), bg),
            ("/hotkeys".to_string(), accent),
            (" ".repeat(40 - 3 - 8), bg),
        ]
    );
    let rows = user_rows("/definitely-not-builtin now", 40);
    let styled = row_runs(&rows[0]);
    // The unrecognized row stays uniform `userMessageText`.
    assert_eq!(
        styled
            .iter()
            .map(|(t, _)| t.as_str())
            .collect::<String>()
            .trim(),
        "> /definitely-not-builtin now"
    );
    assert!(
        styled
            .iter()
            .filter(|(t, s)| s != &bg && t != ">")
            .all(|(_, s)| s == &body),
        "no accent for unrecognized commands: {styled:?}"
    );
}

#[test]
fn user_block_mask_shields_tokens_from_markdown() {
    // The mask exists so markdown cannot eat or emphasize the token
    // text: an `@path` full of asterisks renders verbatim in the token
    // color, and a long token wraps like plain text.
    let (_, _, _, success, _) = user_block_styles();
    let rows = user_rows("use @a*b_c and more", 60);
    let text: String = rows[0].iter().map(|s| s.content.as_str()).collect();
    assert!(
        text.contains("@a*b_c"),
        "the token renders verbatim: {text:?}"
    );
    assert!(
        row_runs(&rows[0])
            .iter()
            .any(|(t, s)| t == "@a*b_c" && *s == success),
        "the token renders in success color"
    );
}

#[test]
fn user_block_plain_sources_stay_plain() {
    // A source holding literal mask-range characters (TS
    // `MASK_LITERAL_PATTERN`) masks nothing at all: the token colors
    // would alias the literals, so the row renders whole.
    let (bg, body, _, _, _) = user_block_styles();
    let rows = user_rows("look \u{E000} at @file", 60);
    let styled: Vec<(String, Style)> = rows[0]
        .iter()
        .map(|s| (s.content.clone(), s.style))
        .collect();
    assert!(
        styled
            .iter()
            .filter(|(t, s)| s != &bg && t != ">")
            .all(|(_, s)| s == &body),
        "a literal-mask source renders whole: {styled:?}"
    );
    // More masked graphemes than the placeholder alphabet holds (TS
    // MASK_CAPACITY = 0xF8FF - 0xE000 + 1 = 6400) mask nothing. (The
    // block's OSC zone-marker spans on the first and last rows are
    // exempt.)
    let long = format!("fix {} now", "@x".repeat(3300));
    let rows = render_user_block(&long, &theme(), "  ", 60);
    let offending: Vec<(String, Style)> = rows
        .iter()
        .flatten()
        .filter(|s| !s.content.contains('\u{1b}'))
        .filter(|s| s.style != body && s.style != bg && s.content != ">")
        .map(|s| (s.content.clone(), s.style))
        .collect();
    assert!(
        offending.is_empty(),
        "over-capacity sources render whole: {offending:?}"
    );
}

#[test]
fn user_block_carries_zone_markers() {
    let rows = render_user_block("first\n\nsecond", &theme(), "  ", 60);
    assert_eq!(rows.len(), 3);
    // The zone-start sequence leads the first block row; the end and
    // final sequences lead the last block row (TS prepends both).
    assert!(crate::osc133::row_markers(&rows[0]).start);
    assert!(crate::osc133::row_markers(&rows[2]).end);
    let first: String = rows[0].iter().map(|s| s.content.as_str()).collect();
    assert!(first.starts_with(crate::osc133::ZONE_START));
    let last: String = rows[2].iter().map(|s| s.content.as_str()).collect();
    assert!(last.starts_with(crate::osc133::ZONE_END_PREFIX));
    // Markers are zero-width: marked rows still measure full width.
    assert_eq!(crate::width::line_width(&rows[0]), 60);
}

#[test]
fn assistant_markers_skip_tool_call_messages() {
    let plain = AssistantMessage {
        blocks: vec![MessageBlock::Text("Done.".to_string())],
        has_tool_calls: false,
        streaming: false,
        error: None,
        aborted: false,
    };
    let rows = render_assistant(
        &plain,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert!(crate::osc133::row_markers(&rows[0]).start);
    assert!(crate::osc133::row_markers(rows.last().unwrap()).end);

    let with_tools = AssistantMessage {
        blocks: vec![MessageBlock::Text("Working.".to_string())],
        has_tool_calls: true,
        streaming: false,
        error: None,
        aborted: false,
    };
    let rows = render_assistant(
        &with_tools,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert_eq!(crate::osc133::row_markers(&rows[0]), RowMarkers::default());
}

#[test]
fn code_block_indent_rides_the_render_calls() {
    // `markdown.codeBlockIndent` (TS getCodeBlockIndent ->
    // getMarkdownThemeWithSettings): the settings string flows through
    // render_assistant / render_user_block into every fenced block.
    let message = AssistantMessage {
        blocks: vec![MessageBlock::Text(
            "intro\n\n```\nfn main() {}\n```".to_string(),
        )],
        has_tool_calls: false,
        streaming: false,
        error: None,
        aborted: false,
    };
    let strip_markers = |row: &str| {
        row.replace(crate::osc133::ZONE_END_PREFIX, "")
            .replace(crate::osc133::ZONE_END, "")
            .trim_end()
            .to_string()
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme(),
        "    ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let flat: Vec<String> = rows
        .iter()
        .map(|line| line.iter().map(|s| s.content.as_str()).collect::<String>())
        .map(|row| strip_markers(&row))
        .collect();
    assert!(
        flat.iter().any(|row| row == "         fn main() {}"),
        "non-default indent applied: {flat:?}"
    );
    // The default (no setting) stays two spaces.
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let flat: Vec<String> = rows
        .iter()
        .map(|line| line.iter().map(|s| s.content.as_str()).collect::<String>())
        .map(|row| strip_markers(&row))
        .collect();
    assert!(
        flat.iter().any(|row| row == "       fn main() {}"),
        "default indent: {flat:?}"
    );
}

#[test]
fn python_card_done_line() {
    let card = ToolCallCard {
        id: "toolu_1".into(),
        name: "python".into(),
        args: serde_json::json!({ "code": "print('visual parity ok')" }),
        started: true,
        result: Some(ToolResultView {
            content: vec![serde_json::json!({ "type": "text", "text": "visual parity ok" })],
            details: serde_json::json!({ "status": "ok", "durationMs": 2 }),
            is_error: false,
        }),
        result_partial: false,
        ..Default::default()
    };
    let rows = render_tool_card(&card, 0, Detail::Overview, &theme(), 100, true);
    let text = rows[0]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    assert!(
        text.contains("ok python  print('visual parity ok') - ^ 1 v 1 lines"),
        "got: {text}"
    );
}

#[test]
fn assistant_error_row_and_spacers() {
    let message = AssistantMessage {
        blocks: vec![MessageBlock::Text("Running the checks.".into())],
        has_tool_calls: false,
        streaming: false,
        error: Some("Error: request failed after retries".into()),
        aborted: false,
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let flat: Vec<String> = rows
        .iter()
        .map(|line| line.iter().map(|s| s.content.as_str()).collect())
        .collect();
    assert!(
        flat[0].starts_with(crate::osc133::ZONE_START),
        "leading spacer carries the OSC-133 start marker: {flat:?}"
    );
    assert!(
        flat.iter().any(|row| row.contains("Error: request failed")),
        "got: {flat:?}"
    );
    // A tool-carrying message opens a step: one blank row, then its body,
    // and no trailing blank before its tool rows.
    let message = AssistantMessage {
        blocks: vec![MessageBlock::Text("body".into())],
        has_tool_calls: true,
        streaming: false,
        error: None,
        aborted: false,
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert_eq!(rows.len(), 2, "one blank row, one body row: {rows:?}");
    assert_eq!(rows[0].len(), 0);
    let body: String = rows[1].iter().map(|s| s.content.as_str()).collect();
    assert!(
        body.starts_with("     body"),
        "agent text at column 5: {body:?}"
    );
    // A tool-only message renders nothing.
    let message = AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: true,
        streaming: false,
        error: None,
        aborted: false,
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme(),
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert!(rows.is_empty(), "got: {rows:?}");
}

/// TS `createErrorComponent` + `formatInlineLoginRecoveryMessage`: an
/// error whose text ends with the expired-login report renders as ONE
/// merged inline line (`{base} - The stored login expired and its refresh failed.`),
/// error-colored behind the step gutter's `x` mark like every other error
/// row, and identical across detail modes (a plain row, never the
/// collapsible component).
#[test]
fn login_recovery_error_renders_one_merged_inline_line() {
    let theme = theme();
    let error_style = theme.fg_style(ThemeColor::Error);
    let message = AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: false,
        streaming: false,
        error: Some("Auth failed. \n\nThe stored login expired and its refresh failed.".into()),
        aborted: false,
    };
    for detail in [Detail::Overview, Detail::Details, Detail::All] {
        let rows = render_assistant(
            &message,
            detail,
            &theme,
            "  ",
            80,
            &mut crate::markdown::MarkdownBlockCache::default(),
        );
        assert_eq!(
            rows,
            vec![
                vec![Span::raw(crate::osc133::ZONE_START)],
                vec![
                    Span::raw(crate::osc133::ZONE_END_PREFIX),
                    Span::raw("   "),
                    Span::styled(crate::glyphs::FAIL, error_style),
                    Span::raw(" "),
                    Span::styled(
                        "Auth failed. - The stored login expired and its refresh failed.",
                        error_style
                    ),
                    Span::raw(" ".repeat(12)),
                ],
            ]
        );
    }
}

/// The exact daemon authentication-failure wording merges: one inline
/// logical line at full width, and the same single line flows across
/// wrapped rows when narrow (the suffix never renders as its own
/// blank-line block).
#[test]
fn login_recovery_merges_the_exact_daemon_error_wording() {
    let theme = theme();
    let error_style = theme.fg_style(ThemeColor::Error);
    let message = AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: false,
        streaming: false,
        error: Some(
            "Authentication failed for \"local-inference\". Credentials may have expired or network is unavailable.\n\nThe stored login expired and its refresh failed."
                .into(),
        ),
        aborted: false,
    };
    let merged = "Authentication failed for \"local-inference\". Credentials may have expired or network is unavailable. - The stored login expired and its refresh failed.";
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme,
        "  ",
        160,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert_eq!(
        rows,
        vec![
            vec![Span::raw(crate::osc133::ZONE_START)],
            vec![
                Span::raw(crate::osc133::ZONE_END_PREFIX),
                Span::raw("   "),
                Span::styled(crate::glyphs::FAIL, error_style),
                Span::raw(" "),
                Span::styled(merged, error_style),
                Span::raw(" ".repeat(4)),
            ],
        ]
    );

    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme,
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let flat: Vec<String> = rows
        .iter()
        .map(|line| {
            line.iter()
                .map(|span| span.content.as_str())
                .collect::<String>()
                .replace(crate::osc133::ZONE_END_PREFIX, "")
                .replace(crate::osc133::ZONE_START, "")
        })
        .collect();
    assert_eq!(flat.len(), 4, "spacer + 3 wrapped rows: {flat:?}");
    assert_eq!(
        flat[1..],
        vec![
            format!(
                "   x Authentication failed for \"local-inference\".{}",
                " ".repeat(11)
            ),
            "     Credentials may have expired or network is unavailable.".to_string(),
            format!(
                "     - The stored login expired and its refresh failed.{}",
                " ".repeat(5)
            ),
        ]
    );
}

/// Only an end-of-text suffix with a non-empty, single-line base merges;
/// every other error shape keeps the normal (collapsible) rows.
#[test]
fn login_recovery_fallthroughs_keep_the_normal_error_rows() {
    let theme = theme();
    let error_style = theme.fg_style(ThemeColor::Error);
    let render = |error: &str, detail: Detail| {
        render_assistant(
            &AssistantMessage {
                blocks: Vec::new(),
                has_tool_calls: false,
                streaming: false,
                error: Some(error.to_string()),
                aborted: false,
            },
            detail,
            &theme,
            "  ",
            60,
            &mut crate::markdown::MarkdownBlockCache::default(),
        )
    };
    // No suffix: the raw single-line error row is unchanged (fence) behind
    // the step gutter's `x`; the failure's report follows it behind the
    // warning `!` and closes the zone.
    let rows = render("Auth failed.", Detail::Overview);
    assert_eq!(
        rows[1],
        vec![
            Span::raw("   "),
            Span::styled(crate::glyphs::FAIL, error_style),
            Span::raw(" "),
            Span::styled("Auth failed.", error_style),
            Span::raw(" ".repeat(43)),
        ]
    );
    let next: Vec<String> = rows[2..]
        .iter()
        .map(|line| line.iter().map(|span| span.content.as_str()).collect())
        .collect();
    assert_eq!(
        next,
        vec![format!(
            "{}   ! No other configured model took the turn.{}",
            crate::osc133::ZONE_END_PREFIX,
            " ".repeat(15)
        )]
    );
    assert!(rows[2..]
        .iter()
        .flatten()
        .filter(|span| !span.content.trim().is_empty() && !span.content.starts_with('\u{1b}'))
        .all(|span| span.style == theme.fg_style(ThemeColor::Warning)));
    // Multi-line base: the collapsible path applies to the full error --
    // the summary row while collapsed, the suffix as its own block while
    // expanded.
    let multi = "Auth failed\nfor provider.\n\nThe stored login expired and its refresh failed.";
    assert_eq!(
        render(multi, Detail::Overview)[1],
        vec![
            Span::raw(crate::osc133::ZONE_END_PREFIX),
            Span::raw("   "),
            Span::styled(crate::glyphs::FAIL, error_style),
            Span::raw(" "),
            Span::styled("Auth failed ", error_style),
            Span::raw(" ".repeat(43)),
        ]
    );
    let flat: Vec<String> = render(multi, Detail::All)
        .iter()
        .map(|line| {
            line.iter()
                .map(|span| span.content.as_str())
                .collect::<String>()
                .replace(crate::osc133::ZONE_END_PREFIX, "")
                .replace(crate::osc133::ZONE_START, "")
        })
        .collect();
    assert_eq!(
        flat,
        vec![
            String::new(),
            format!("   x Auth failed{}", " ".repeat(44)),
            format!("     for provider.{}", " ".repeat(42)),
            // The error's empty line pads to a full-width spaces row
            // (TS `collapsible-error.ts` renderText: `rawLine || " "`
            // then pad to width); `render_collapsible_error` matches
            // that -- never a truly blank row inside the error body.
            " ".repeat(60),
            format!(
                "     The stored login expired and its refresh failed.{}",
                " ".repeat(7)
            ),
        ]
    );
    // Suffix not at the end: no merge, the collapsed summary stands.
    let trailing =
        "Auth failed.\n\nThe stored login expired and its refresh failed.\nProvider degraded.";
    assert_eq!(
        render(trailing, Detail::Overview)[1],
        vec![
            Span::raw(crate::osc133::ZONE_END_PREFIX),
            Span::raw("   "),
            Span::styled(crate::glyphs::FAIL, error_style),
            Span::raw(" "),
            Span::styled("Auth failed. ", error_style),
            Span::raw(" ".repeat(42)),
        ]
    );
}

/// TS `AssistantMessageComponent.rebuild`'s aborted arm: the aborted
/// message renders its "Operation aborted" row inside the component,
/// in the theme's error color with no "Error: " prefix, behind a
/// spacer; a non-generic errorMessage renders itself.
#[test]
fn aborted_assistant_message_renders_the_red_abort_row() {
    let theme = theme();
    let message = AssistantMessage {
        blocks: vec![MessageBlock::Text("Partial answer.".into())],
        has_tool_calls: true,
        streaming: false,
        error: Some("Operation aborted".into()),
        aborted: true,
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme,
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let abort_row_index = rows
        .iter()
        .position(|line| {
            line.iter()
                .any(|span| span.content.contains("Operation aborted"))
        })
        .expect("the aborted row never rendered");
    // The row before is the spacer TS `rebuild` adds, the row is
    // error-colored with the plain text (no "Error: " prefix), and the
    // abort row closes the message (no trailing blank before the tool
    // rows).
    assert_eq!(
        rows[abort_row_index - 1].len(),
        0,
        "no spacer before the abort row"
    );
    let error_style = theme.fg_style(ThemeColor::Error);
    let abort_text = rows[abort_row_index]
        .iter()
        .find(|span| span.content.contains("Operation aborted"))
        .expect("the abort span");
    assert_eq!(
        abort_text.style, error_style,
        "the abort row is not error-colored"
    );
    assert!(
        !rows[abort_row_index]
            .iter()
            .any(|span| span.content.contains("Error: ")),
        "unexpected error prefix"
    );
    assert_eq!(abort_row_index + 1, rows.len(), "no trailing spacer");
    // A provider-supplied abort reason renders instead of the generic
    // text (TS: every errorMessage but "Request was aborted" wins).
    let message = AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: false,
        streaming: false,
        error: Some("aborted by the user".into()),
        aborted: true,
    };
    let rows = render_assistant(
        &message,
        Detail::Overview,
        &theme,
        "  ",
        60,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    assert!(
        rows.iter().any(|line| {
            line.iter()
                .any(|span| span.content.contains("aborted by the user"))
        }),
        "the custom abort reason never rendered: {rows:?}"
    );
}

#[test]
fn loader_line_shape() {
    let working = WorkingState {
        phase: crate::activity::TurnPhase::Writing,
        message: None,
        download: true,
        tokens: 72,
        elapsed_secs: 1,
    };
    let rows = render_loader(&working, 4, &theme(), 100);
    assert_eq!(rows.len(), 2);
    let text = rows[1]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    assert!(text.contains("| Writing - 1s - v 72 tokens"));
}

/// TS `Loader`: `${spinnerColorFn(frame)} ${messageColorFn(msg)}` --
/// the gap between the spinner and the label sits between chalk's two
/// colored runs, so the emitted row resets to default fg there instead
/// of carrying the label color over the gap.
#[test]
fn loader_gap_between_spinner_and_label_is_unstyled() {
    let working = WorkingState {
        phase: crate::activity::TurnPhase::Writing,
        message: None,
        download: true,
        tokens: 72,
        elapsed_secs: 1,
    };
    let t = theme();
    let accent = t.fg_style(ThemeColor::Accent);
    let muted = t.fg_style(ThemeColor::Muted);
    let rows = render_loader(&working, 0, &t, 100);
    assert_eq!(
        rows[1][..4],
        [
            Span::styled(" ", Style::default()),
            Span::styled(crate::glyphs::SPINNER[0], accent),
            Span::raw(" "),
            Span::styled("Writing - 1s - v 72 tokens", muted),
        ]
    );
}

/// While a tool owns the working message (python-kernel bootstrap), the
/// loader shows "<message> <elapsed>" and drops the activity label and
/// the token count (TS `getWorkingLoaderMessage`).
#[test]
fn loader_working_message_replaces_the_activity_label() {
    let working = WorkingState {
        phase: crate::activity::TurnPhase::RunningTool,
        message: Some("\u{203a} setting up python kernel (one-time, ~30s)\u{2026}".into()),
        download: true,
        tokens: 72,
        elapsed_secs: 3,
    };
    let rows = render_loader(&working, 4, &theme(), 100);
    let text = rows[1]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    assert!(
        text.contains("| \u{203a} setting up python kernel (one-time, ~30s)\u{2026} 3s"),
        "got: {text}"
    );
    assert!(!text.contains("Executing"));
    assert!(!text.contains("72 tokens"));
}

/// TS `formatWorkingElapsed`: "3s" below a minute, then "1m 05s",
/// "1h 02m 03s", "1d 02h 03m 04s".
#[test]
fn elapsed_label_formats_like_ts() {
    assert_eq!(format_working_elapsed(3), "3s");
    assert_eq!(format_working_elapsed(65), "1m 05s");
    assert_eq!(format_working_elapsed(3723), "1h 02m 03s");
    assert_eq!(format_working_elapsed(93784), "1d 02h 03m 04s");
}

/// TS `message_end`'s aborted arm: the live abort row carries the
/// client's own retry count and working-elapsed suffix (the wire row
/// never does; the rebuild keeps the plain stored text).
#[test]
fn live_abort_text_matches_ts() {
    assert_eq!(live_abort_text(0, None), "Operation aborted");
    assert_eq!(live_abort_text(0, Some(3)), "Operation aborted - 3s");
    assert_eq!(
        live_abort_text(1, Some(2)),
        "Aborted after 1 retry attempt - 2s"
    );
    assert_eq!(
        live_abort_text(2, Some(65)),
        "Aborted after 2 retry attempts - 1m 05s"
    );
}

/// A foldable block over the head folds to `FOLD_HEAD` rows plus one dim
/// count; at `Detail::All`, and under the fold threshold, it shows in
/// full; a block that never folds shows in full at every level.
#[test]
fn a_foldable_block_folds_to_its_head_with_a_count() {
    let theme = theme();
    let width = 60;
    let rows: Vec<Line> = (0..FOLD_HEAD + 4).map(|_| Vec::new()).collect();
    let folded = fold_rows(rows.clone(), true, Detail::Details, &theme, width, 5);
    assert_eq!(folded.len(), FOLD_HEAD + 1);
    let tail = folded[FOLD_HEAD]
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>();
    assert!(tail.starts_with("     ... +4 lines"), "{tail}");
    assert_eq!(
        fold_rows(rows.clone(), true, Detail::All, &theme, width, 5).len(),
        rows.len()
    );
    let short: Vec<Line> = (0..FOLD_HEAD).map(|_| Vec::new()).collect();
    assert_eq!(
        fold_rows(short.clone(), true, Detail::Overview, &theme, width, 5).len(),
        short.len()
    );
    assert_eq!(
        fold_rows(rows.clone(), false, Detail::Overview, &theme, width, 5).len(),
        rows.len()
    );
}

fn thinking_message() -> AssistantMessage {
    AssistantMessage {
        blocks: vec![
            MessageBlock::Thinking(
                "First read `src/hello.rs` to see what it prints.\n\nThen patch it.".into(),
            ),
            MessageBlock::Text("Reading the file.".into()),
        ],
        has_tool_calls: true,
        streaming: false,
        error: None,
        aborted: false,
    }
}

/// `overview` collapses thinking to its one dim summary row in the step
/// column, the text under it at the agent text column, no blank row
/// between them (one step).
#[test]
fn overview_collapses_thinking_to_one_dim_row() {
    let theme = theme();
    let rows = render_assistant(
        &thinking_message(),
        Detail::Overview,
        &theme,
        "  ",
        80,
        &mut crate::markdown::MarkdownBlockCache::default(),
    );
    let summary = "   + thinking: First read src/hello.rs to see what it prints.";
    assert_eq!(
        rows[1],
        vec![
            Span::styled(summary, theme.fg_style(ThemeColor::Dim)),
            Span::raw(" ".repeat(80 - summary.len())),
        ]
    );
    let text: Vec<String> = rows
        .iter()
        .map(|row| row.iter().map(|s| s.content.as_str()).collect::<String>())
        .map(|row| row.trim_end().to_string())
        .collect();
    assert_eq!(text, ["", summary, "     Reading the file."]);
}

/// `details` folds the settled thinking to its one dim summary row (the
/// expanded block was the transcript's wall); `all` keeps it expanded
/// under a dim `- thinking` header, its paragraphs dense behind the dim
/// `| ` bar.
#[test]
fn details_folds_settled_thinking_and_all_expands_it() {
    let theme = theme();
    let dim = theme.fg_style(ThemeColor::Dim);
    let render = |detail| {
        render_assistant(
            &thinking_message(),
            detail,
            &theme,
            "  ",
            80,
            &mut crate::markdown::MarkdownBlockCache::default(),
        )
    };
    let summary = "   + thinking: First read src/hello.rs to see what it prints.";
    let details = render(Detail::Details);
    assert_eq!(
        details[1],
        vec![
            Span::styled(summary, dim),
            Span::raw(" ".repeat(80 - summary.len())),
        ]
    );
    let all = render(Detail::All);
    let text: Vec<String> = all
        .iter()
        .map(|row| row.iter().map(|s| s.content.as_str()).collect::<String>())
        .map(|row| row.trim_end().to_string())
        .collect();
    assert_eq!(
        text,
        [
            "",
            "   - thinking",
            "   | First read src/hello.rs to see what it prints.",
            "   | Then patch it.",
            "     Reading the file.",
        ]
    );
    assert!(all[2]
        .iter()
        .any(|span| span.content == "| " && span.style == dim));
}

/// Step commentary (the text of a message with tool calls) reads in the
/// secondary tier (`muted`); the answer keeps the body colour (`mdBody`).
#[test]
fn step_commentary_is_muted_and_the_answer_is_body() {
    let theme = theme();
    let text_style = |message: &AssistantMessage| {
        let rows = render_assistant(
            message,
            Detail::Overview,
            &theme,
            "  ",
            80,
            &mut crate::markdown::MarkdownBlockCache::default(),
        );
        rows.iter()
            .flatten()
            .find(|span| span.content.contains("Reading the file."))
            .expect("the text span")
            .style
    };
    let commentary = thinking_message();
    assert_eq!(text_style(&commentary), theme.fg_style(ThemeColor::Muted));
    let answer = AssistantMessage {
        has_tool_calls: false,
        ..commentary
    };
    assert_eq!(text_style(&answer), theme.fg_style(ThemeColor::MdBody));
}

/// The user header's `>` mark is the accent on the band.
#[test]
fn the_user_mark_is_the_accent() {
    let (_, _, accent, _, _) = user_block_styles();
    let rows = user_rows("hi", 20);
    let mark = rows[0]
        .iter()
        .find(|span| span.content == ">")
        .expect("the user mark");
    assert_eq!(mark.style, accent);
}

/// The summary joins the first paragraph's lines and cuts it with the
/// ASCII ellipsis at the row's width less the right margin.
#[test]
fn the_thinking_summary_cuts_with_the_ascii_ellipsis() {
    let summary = crate::rows::thinking_summary("**Plan**: read\nthe `file` then\n\npatch", 30);
    assert!(
        summary.starts_with("   + thinking: Plan: read"),
        "{summary}"
    );
    assert!(summary.ends_with("..."), "{summary}");
    assert!(crate::width::str_width(&summary) <= 29, "{summary}");
    assert_eq!(
        crate::rows::thinking_summary("short\nline", 40),
        "   + thinking: short line"
    );
}
