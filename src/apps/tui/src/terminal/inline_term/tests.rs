use super::*;
use crate::Span;

fn rows(texts: &[&str]) -> Vec<Line> {
  texts
    .iter()
    .map(|t| vec![Span::raw((*t).to_string())])
    .collect()
}
/// Every frame the writer emits is a sequence-complete byte stream:
/// each ESC in it starts a sequence that ends within the same
/// frame, so a slow or primitive client can never be left with a
/// half-received escape or OSC string waiting for a terminator the
/// next frame brings (rows carrying raw or unterminated sequences
/// are cleaned or rejected before they reach the wire).
#[test]
fn painted_frames_carry_no_unterminated_sequence() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut link: Line = vec![Span::raw("see ")];
  link.push(Span::raw(format!(
    "{}page{}",
    crate::render::hyperlinks::osc8_open("https://x.example"),
    OSC8_CLOSE
  )));
  // An unterminated CSI, an OSC 133 zone prefix, and a raw OSC 8
  // open with no close in the row text itself.
  let mut marked: Line = vec![Span::raw("\x1b[9 tail ")];
  crate::terminal::osc133::mark_start(&mut marked);
  let live = vec![link, marked, rows(&["plain"])[0].clone()];
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history: &[],
        live: &live,
        cursor: None,
      },
    )
    .unwrap();
  assert_eq!(painted, Painted::Drawn);
  let bytes = String::from_utf8(out).unwrap();
  let mut rest = bytes.as_str();
  while let Some(at) = rest.find('\x1b') {
    let len = crate::render::width::escape_len(&rest[at..])
      .unwrap_or_else(|| panic!("unterminated sequence at {at:?} in {bytes:?}"));
    rest = &rest[at + len..];
  }
}

/// OSC 133 zone markers never reach the wire: a phone or gateway
/// client that half-parses shell-integration strings cannot turn
/// them into garbage, because `cells_only` strips every sequence
/// but SGR and OSC 8 before a frame is written.
#[test]
fn painted_frames_carry_no_zone_markers() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut first: Line = vec![Span::raw("> hi")];
  crate::terminal::osc133::mark_start(&mut first);
  let mut last: Line = vec![Span::raw("done")];
  crate::terminal::osc133::mark_end(&mut last);
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history: &[first],
        live: &[last],
        cursor: None,
      },
    )
    .unwrap();
  assert_eq!(painted, Painted::Drawn);
  let bytes = String::from_utf8(out).unwrap();
  assert!(!bytes.contains("\x1b]133"), "{bytes:?}");
}

/// A tab would jump the terminal's cursor to its next tab stop and
/// desync the measured row: the writer expands it to three spaces.
#[test]
fn rows_expand_tabs_at_paint() {
  let row = vec![
    Span::raw("a\tb"),
    Span::styled(
      "\tc",
      crate::render::style::Style::new().add_modifier(crate::render::style::Modifier::BOLD),
    ),
  ];
  assert_eq!(encode_row(&row), "a   b\x1b[1m   c\x1b[0m");
}

fn paint(term: &mut InlineTerminal, screen: &mut Vt, history: &[&str], live: &[&str]) {
  paint_lines(term, screen, &rows(history), &rows(live));
}

/// Paint a frame whose own update must pass its check, and show it
/// on `screen`.
fn paint_lines(term: &mut InlineTerminal, screen: &mut Vt, history: &[Line], live: &[Line]) {
  let painted = paint_frame(term, screen, history, live, None);
  assert_eq!(painted, Painted::Drawn);
}

fn paint_frame(
  term: &mut InlineTerminal,
  screen: &mut Vt,
  history: &[Line],
  live: &[Line],
  cursor: Option<LiveCursor>,
) -> Painted {
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history,
        live,
        cursor,
      },
    )
    .unwrap();
  screen.feed(&String::from_utf8(out).unwrap());
  painted
}

/// `text` as a soft-wrapped block at `width`, then `after` as plain
/// rows.
fn block_then(text: &str, width: usize, after: &[&str]) -> Vec<Line> {
  let mut lines =
    crate::render::soft_wrap::rows(" ", text, crate::render::style::Style::default(), width);
  lines.extend(rows(after));
  lines
}

const LINK: &str = "https://x.example/authorize?code=true&client_id=abc&state=xyz";

#[test]
fn a_soft_wrapped_block_reads_as_one_logical_line() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 8);
  let mut screen = Vt::new(20, 8);
  let live = block_then(LINK, 20, &["", "> |"]);
  paint_lines(&mut term, &mut screen, &[], &live);
  assert_eq!(
    screen.all(),
    [
      " https://x.example/a",
      "uthorize?code=true&c",
      "lient_id=abc&state=x",
      "yz",
      "",
      "> |"
    ]
  );
  assert_eq!(
    screen.logical(),
    [format!(" {LINK}"), String::new(), "> |".to_string()]
  );
}

/// A changed piece rewrites the whole block, and the rows around it
/// stay where the writer tracks them.
#[test]
fn a_changed_block_is_rewritten_whole_in_place() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 8);
  let mut screen = Vt::new(20, 8);
  paint_lines(&mut term, &mut screen, &[], &block_then(LINK, 20, &["> |"]));
  let other = LINK.replace("xyz", "q");
  paint_lines(
    &mut term,
    &mut screen,
    &[],
    &block_then(&other, 20, &["> a"]),
  );
  paint(&mut term, &mut screen, &[], &["top", "> b"]);
  assert_eq!(screen.all(), ["top", "> b"]);
  paint_lines(
    &mut term,
    &mut screen,
    &[],
    &block_then(&other, 20, &["> c"]),
  );
  assert_eq!(screen.logical(), [format!(" {other}"), "> c".to_string()]);
}

/// A block appended at the bottom of the screen scrolls it by its own
/// rows only: later frames still land on the right rows.
#[test]
fn a_block_appended_at_the_bottom_keeps_the_row_count_exact() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 6);
  let mut screen = Vt::new(20, 6);
  screen.feed("x\r\ny\r\nz\r\n");
  paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
  let mut live = rows(&["a"]);
  live.extend(block_then(LINK, 20, &["> |"]));
  paint_lines(&mut term, &mut screen, &[], &live);
  live.pop();
  live.extend(rows(&["> typed"]));
  paint_lines(&mut term, &mut screen, &[], &live);
  assert_eq!(
    screen.logical(),
    [
      "x".to_string(),
      "y".to_string(),
      "z".to_string(),
      "a".to_string(),
      format!(" {LINK}"),
      "> typed".to_string()
    ]
  );
}

#[test]
fn a_block_in_history_stays_one_logical_line_in_scrollback() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 3);
  let mut screen = Vt::new(20, 3);
  paint(&mut term, &mut screen, &[], &["live"]);
  paint_lines(
    &mut term,
    &mut screen,
    &block_then(LINK, 20, &["done"]),
    &rows(&["live"]),
  );
  assert_eq!(
    screen.logical(),
    [format!(" {LINK}"), "done".to_string(), "live".to_string()]
  );
}

/// A block whose head is clipped off the top of the screen starts at
/// its first shown row.
#[test]
fn a_clipped_block_starts_at_its_first_shown_row() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 3);
  let mut screen = Vt::new(20, 3);
  paint_lines(&mut term, &mut screen, &[], &block_then(LINK, 20, &["> |"]));
  assert_eq!(screen.all(), ["lient_id=abc&state=x", "yz", "> |"]);
  assert_eq!(screen.logical(), ["lient_id=abc&state=xyz", "> |"]);
}

#[test]
fn history_lands_above_the_redrawn_live_area() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["thinking", "> |"]);
  paint(&mut term, &mut screen, &[], &["thinking.", "reply", "> |"]);
  paint(&mut term, &mut screen, &["you: hi", "reply"], &["> |"]);
  assert_eq!(screen.all(), ["you: hi", "reply", "> |"]);
}

/// Regression: a frame with history rows erased below its last live
/// row after writing it, which cut the last cell of a row that fills
/// the width (the editor box's corner).
#[test]
fn a_full_width_last_row_keeps_its_last_cell_below_history() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(20, 6);
  let mut screen = Vt::new(20, 6);
  let corner = format!("└{}┘", "─".repeat(18));
  paint(&mut term, &mut screen, &["you: hi"], &["> |", &corner]);
  assert_eq!(screen.all(), ["you: hi", "> |", corner.as_str()]);
}

#[test]
fn a_shrinking_live_area_erases_the_rows_below_it() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["a", "b", "c", "d"]);
  paint(&mut term, &mut screen, &[], &["a", "x"]);
  assert_eq!(screen.all(), ["a", "x"]);
}

#[test]
fn history_past_the_screen_height_scrolls_into_scrollback() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 3);
  let mut screen = Vt::new(40, 3);
  paint(&mut term, &mut screen, &[], &["live"]);
  paint(
    &mut term,
    &mut screen,
    &["1", "2", "3", "4"],
    &["live", "edit"],
  );
  paint(&mut term, &mut screen, &[], &["live!", "edit"]);
  assert_eq!(screen.all(), ["1", "2", "3", "4", "live!", "edit"]);
}

#[test]
fn a_live_area_taller_than_the_screen_keeps_its_bottom_rows() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 2);
  let mut screen = Vt::new(40, 2);
  paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
  paint(&mut term, &mut screen, &[], &["a", "b", "z"]);
  assert_eq!(screen.all(), ["b", "z"]);
}

#[test]
fn release_leaves_the_live_area_as_output_and_starts_below_it() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["last frame", "> |"]);
  let mut out = Vec::new();
  term.release(&mut out).unwrap();
  screen.feed(&String::from_utf8(out).unwrap());
  paint(&mut term, &mut screen, &[], &["next"]);
  assert_eq!(screen.all(), ["last frame", "> |", "next"]);
}

#[test]
fn an_open_hyperlink_is_closed_at_the_row_end() {
  let row = vec![Span::raw(format!("{OSC8_OPEN_PREFIX}https://x\x1b\\link"))];
  assert!(encode_row(&row).ends_with(OSC8_CLOSE));
  let closed = vec![Span::raw(format!(
    "{OSC8_OPEN_PREFIX}https://x\x1b\\link{OSC8_CLOSE}"
  ))];
  assert_eq!(encode_row(&closed).matches(OSC8_CLOSE).count(), 1);
}

#[test]
fn a_hidden_cursor_still_moves_to_the_caret() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  term.set_cursor_visible(false);
  let live = rows(&["> hi", "footer"]);
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history: &[],
        live: &live,
        cursor: Some(LiveCursor { row: 0, col: 4 }),
      },
    )
    .unwrap();
  assert_eq!(painted, Painted::Drawn);
  let bytes = String::from_utf8(out).unwrap();
  assert!(
    bytes.ends_with("\x1b[1A\r\x1b[4C\x1b[?7h\x1b[?2026l"),
    "{bytes:?}"
  );
  assert!(!bytes.contains("\x1b[?25h"));
}

#[test]
fn the_crash_park_lands_below_the_last_painted_live_area() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  let live = rows(&["> hi", "tray", "footer"]);
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history: &[],
        live: &live,
        cursor: Some(LiveCursor { row: 0, col: 4 }),
      },
    )
    .unwrap();
  assert_eq!(painted, Painted::Drawn);
  park_below_live(&mut out);
  screen.feed(&String::from_utf8(out).unwrap());
  screen.feed("$ ");
  assert_eq!(screen.all(), ["> hi", "tray", "footer", "$ "]);
  let mut again = Vec::new();
  park_below_live(&mut again);
  assert!(again.is_empty(), "a second park writes nothing");
}

/// A bordered box `width` cells wide, like the editor's.
fn editor_box(width: usize, body: &str) -> Vec<Line> {
  let inner = width - 2;
  [
    format!("┌{}┐", "─".repeat(inner)),
    format!("│{body:<inner$}│"),
    format!("└{}┘", "─".repeat(inner)),
  ]
  .into_iter()
  .map(|text| vec![Span::raw(text)])
  .collect()
}

fn texts(lines: &[Line]) -> Vec<String> {
  lines
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

/// A width change keeps scrollback as written: the terminal reflows
/// it, and the next frame redraws only the live area from where the
/// reflow put it, never a history row or a screen or scrollback
/// clear. A full-width box exercises the reflow both ways.
#[test]
fn a_resize_keeps_scrollback_and_redraws_only_the_live_area() {
  let _global = live_area_lock();
  for new_width in [30_u16, 50] {
    let mut term = InlineTerminal::new(40, 8);
    let mut screen = Vt::new(40, 8);
    let mut history: Vec<Line> = (1..=12)
      .map(|n| vec![Span::raw(format!("history {n:02} {}", "=".repeat(29)))])
      .collect();
    history.extend(block_then(LINK, 40, &["done"]));
    paint_lines(&mut term, &mut screen, &history, &editor_box(40, "> draft"));
    let before = screen.logical();
    let kept = before[..before.len() - 3].to_vec();

    screen.resize(usize::from(new_width), 8);
    term.set_width(new_width);
    let live = editor_box(usize::from(new_width), "> draft");
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &[],
          live: &live,
          cursor: Some(LiveCursor { row: 1, col: 8 }),
        },
      )
      .unwrap();
    assert_eq!(painted, Painted::Redrawn);
    let bytes = String::from_utf8(out).unwrap();
    for gone in ["\x1b[3J", "\x1b[2J", "history", "done", "example"] {
      assert!(!bytes.contains(gone), "{gone:?} in {bytes:?}");
    }
    screen.feed(&bytes);
    assert_eq!(screen.logical(), [kept.clone(), texts(&live)].concat());
    let all = screen.all();
    assert_eq!(all[all.len() - 3..], texts(&live));

    // The shadow screen follows the reflow: the next frame is a
    // plain update again.
    let typed = editor_box(usize::from(new_width), "> draft!");
    let painted = paint_frame(
      &mut term,
      &mut screen,
      &[],
      &typed,
      Some(LiveCursor { row: 1, col: 9 }),
    );
    assert_eq!(painted, Painted::Drawn);
    assert_eq!(screen.logical(), [kept, texts(&typed)].concat());
  }
}

/// A shadow screen out of step with the state tracked fails the
/// update check; the full redraw starts from the shadow's cursor,
/// passes, and puts the screen right.
#[test]
fn a_desynced_live_area_is_redrawn_whole() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
  // The writer believes the cursor is on row 0; it is on row 2, so
  // the update's moves land two rows too low.
  term.cursor_row = 0;
  let painted = paint_frame(&mut term, &mut screen, &[], &rows(&["a", "B", "C"]), None);
  assert_eq!(painted, Painted::Redrawn);
  assert_eq!(screen.all(), ["a", "B", "C"]);
}

/// A changed block whose write the bytes drop fails the check, even
/// though its rows on the screen copy are the shadow's own: the
/// frame then goes to the full redraw (`Painted::Redrawn`). The same
/// holds for a blank row that should now show text.
#[test]
fn a_changed_block_the_bytes_never_write_fails_the_check() {
  let _global = live_area_lock();
  let cases = [
    (["a", "b", "c"], r#"live row 1 shows "b", expected "B""#),
    (["a", "", "c"], r#"live row 1 shows "", expected "B""#),
  ];
  for (before, failure) in cases {
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &before);
    let mut probe = term.clone();
    let old = std::mem::take(&mut probe.live);
    let encoded = encode_rows(&rows(&["a", "B", "c"]));
    let write = format!("{ERASE_LINE}{}", encoded[1].text);
    let bytes = probe.frame_bytes(Redraw::Diff, &old, &[], encoded, None);
    assert!(bytes.contains(&write), "{bytes:?}");
    let dropped = bytes.replacen(&write, "", 1);
    let candidate = probe.check(dropped, &old, &[], None);
    assert_eq!(
      (candidate.failure.as_deref(), candidate.check()),
      (Some(failure), Check::Fail)
    );
  }
}

/// A frame no check lets through writes nothing and is reported; its
/// history rows go out with the next frame, in order.
#[test]
fn a_frame_both_checks_reject_is_not_written_and_its_history_waits() {
  let _global = live_area_lock();
  let _stale = take_rejection();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["> |"]);
  // An image row whose raw text moves the cursor up.
  let image = "\x1b[2A\x1b_Ga=T;QUJD\x1b\\";
  let mut out = Vec::new();
  let painted = term
    .paint(
      &mut out,
      InlineFrame {
        history: &rows(&["kept 1"]),
        live: &rows(&[image, "> |"]),
        cursor: None,
      },
    )
    .unwrap();
  let Painted::Rejected(rejection) = painted else {
    panic!("the frame was shown: {painted:?}");
  };
  assert_eq!(take_rejection(), Some(rejection));
  assert_eq!(out.len(), 0);
  paint(&mut term, &mut screen, &["kept 2"], &["> |"]);
  assert_eq!(screen.all(), ["kept 1", "kept 2", "> |"]);
}

/// Rejections never end the surface: a release with history still
/// pending reports it instead of dropping it; ten frames in a row
/// that fail all three checks each come back as
/// `Painted::Rejected`, the log holds the 1st, 2nd, 4th and 8th of
/// them, and the next good frame is shown.
#[test]
fn rejections_in_a_row_never_end_the_surface() {
  let _global = live_area_lock();
  let _stale = take_rejection();
  let logged = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
  let sink = std::sync::Arc::clone(&logged);
  log_rejections_with(Box::new(move |message| {
    sink
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(message.to_string());
  }));
  let image = "\x1b[2A\x1b_Ga=T;QUJD\x1b\\";
  let bad = rows(&[image, "> |"]);
  let reject = |term: &mut InlineTerminal, history: &[&str]| {
    term.paint(
      &mut Vec::new(),
      InlineFrame {
        history: &rows(history),
        live: &bad,
        cursor: None,
      },
    )
  };
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["> |"]);
  assert!(matches!(
    reject(&mut term, &["k1", "k2", "k3"]).unwrap(),
    Painted::Rejected(_)
  ));
  logged
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clear();
  term.release(&mut Vec::new()).unwrap();
  assert_eq!(
    take_rejection(),
    Some(Rejection {
      message: "3 history rows of rejected frames are not on screen yet; \
                          the next frame writes them"
        .to_string()
    })
  );
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &["a1", "a2", "a3"], &["> |"]);
  logged
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clear();
  let mut shown: Vec<String> = ["a1", "a2", "a3"].map(String::from).to_vec();
  for frame in 0..10 {
    let rows: Vec<String> = (1..=3).map(|at| format!("h{frame}.{at}")).collect();
    let rows_ref: Vec<&str> = rows.iter().map(String::as_str).collect();
    assert!(matches!(
      reject(&mut term, &rows_ref).unwrap(),
      Painted::Rejected(_)
    ));
    shown.extend(rows);
  }
  let counts: Vec<String> = logged
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .iter()
    .filter_map(|line| line.rsplit_once(" (").map(|(_, count)| count.to_string()))
    .collect();
  assert_eq!(
    counts,
    ["1 in a row)", "2 in a row)", "4 in a row)", "8 in a row)"]
  );
  paint(&mut term, &mut screen, &[], &["> a"]);
  shown.push("> a".to_string());
  assert_eq!(screen.all(), shown);
  *REJECTION_LOG.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// The shell around the compiled paint decision: each redraw is built
/// only when the core asks for its check, and the frame the core picks
/// is the one its attempt built (all eight check triples).
#[test]
fn paint_decision_builds_each_redraw_only_when_asked() {
  use Check::{Fail, Pass};
  let shown = |frame, redraw| Painting::Shown { frame, redraw };
  let table = [
    ([Pass, Pass, Pass], shown("frame", Redraw::Diff), 0),
    ([Pass, Pass, Fail], shown("frame", Redraw::Diff), 0),
    ([Pass, Fail, Pass], shown("frame", Redraw::Diff), 0),
    ([Pass, Fail, Fail], shown("frame", Redraw::Diff), 0),
    ([Fail, Pass, Pass], shown("full", Redraw::Full), 1),
    ([Fail, Pass, Fail], shown("full", Redraw::Full), 1),
    ([Fail, Fail, Pass], Painting::Fresh { frame: "fresh" }, 2),
    ([Fail, Fail, Fail], Painting::Kept { frame: "frame" }, 2),
  ];
  for ([first, second, third], painting, built) in table {
    let mut ran = Vec::new();
    let got = paint_decision("frame", first, |attempt| {
      ran.push(attempt);
      match attempt {
        Attempt::Full => ("full", second),
        Attempt::Fresh => ("fresh", third),
      }
    });
    assert_eq!(got, painting);
    assert_eq!(ran, [Attempt::Full, Attempt::Fresh][..built]);
  }
}

/// A styled transcript row 80 to 120 cells wide, in the colors of
/// `theme`.
fn styled_row(theme: &crate::preferences::theme::Theme, n: usize) -> Line {
  use crate::preferences::theme::ThemeColor;
  use crate::render::style::Modifier;
  const PROSE: &str = "the quick brown fox jumps over the lazy dog while the agent streams ";
  let width = 80 + n * 7 % 41;
  vec![
    theme.fg(ThemeColor::BorderMuted, "│ "),
    Span::raw(
      PROSE
        .chars()
        .cycle()
        .skip(n % 13)
        .take(width - 24)
        .collect::<String>(),
    ),
    Span::styled(
      format!(" `fn row_{:05}()` ", n % 100_000),
      theme
        .fg_style(ThemeColor::Muted)
        .add_modifier(Modifier::BOLD),
    ),
    theme.fg(ThemeColor::Success, "→ ok"),
  ]
}

/// The cost of the off-screen check: a first frame with 5,000
/// history rows under a 40-row live area, then 300 streaming frames.
/// Run with `--ignored --nocapture`.
#[test]
#[ignore = "measurement; prints timings"]
fn verify_cost_on_a_large_transcript() {
  use std::time::{Duration, Instant};
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(120, 50);
  let mut sink = Vec::new();
  let theme = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  );
  let history: Vec<Line> = (0..5_000).map(|n| styled_row(&theme, n)).collect();
  let live_at = |frame: usize| -> Vec<Line> {
    let mut live: Vec<Line> = (0..37).map(|n| styled_row(&theme, 10_000 + n)).collect();
    for (offset, row) in live[34..].iter_mut().enumerate() {
      row.push(Span::raw(format!(" {}", frame * 3 + offset)));
    }
    live.extend(editor_box(120, "> draft"));
    live
  };
  let mut measure = |term: &mut InlineTerminal, history: &[Line], live: &[Line]| {
    let mut probe = term.clone();
    let started = Instant::now();
    let painted = term
      .paint(
        &mut sink,
        InlineFrame {
          history,
          live,
          cursor: None,
        },
      )
      .unwrap();
    let total = started.elapsed();
    assert_eq!(painted, Painted::Drawn);
    let old = std::mem::take(&mut probe.live);
    let encoded_history = encode_rows(history);
    let bytes = probe.frame_bytes(
      Redraw::Diff,
      &old,
      &encoded_history,
      encode_rows(live),
      None,
    );
    let started = Instant::now();
    let candidate = probe.check(bytes, &old, &encoded_history, None);
    let verify = started.elapsed();
    assert_eq!(candidate.failure, None);
    sink.clear();
    (total, verify)
  };
  let (first_total, first_verify) = measure(&mut term, &history, &live_at(0));
  let frames: Vec<(Duration, Duration)> = (1..=300)
    .map(|frame| measure(&mut term, &[], &live_at(frame)))
    .collect();
  let micros = |pick: &dyn Fn(&(Duration, Duration)) -> Duration| {
    let all: Vec<f64> = frames.iter().map(|f| pick(f).as_secs_f64() * 1e6).collect();
    (
      all.iter().sum::<f64>() / all.len() as f64,
      all.iter().copied().fold(0.0, f64::max),
    )
  };
  let with = micros(&|f| f.0);
  let check = micros(&|f| f.1);
  let without = micros(&|f| f.0.saturating_sub(f.1));
  println!(
    "first frame: paint {:.0} us, check {:.0} us",
    first_total.as_secs_f64() * 1e6,
    first_verify.as_secs_f64() * 1e6
  );
  println!("300 frames, mean/max us: paint with check {:.1}/{:.1}, check {:.1}/{:.1}, paint without check {:.1}/{:.1}",
            with.0, with.1, check.0, check.1, without.0, without.1);
}

/// Control characters in row text never move the cursor: `\r`, `\n`,
/// backspace, BEL, NEL and cursor or erase sequences are dropped (the
/// width measure counts them zero), and the text after an escape the
/// measure does not know (`ESC 7`) prints as the measure counts it. So
/// every row stays on its own line and the frame's own update passes
/// its check.
#[test]
fn control_characters_in_rows_never_move_the_cursor() {
  let _global = live_area_lock();
  let mut term = InlineTerminal::new(40, 6);
  let mut screen = Vt::new(40, 6);
  paint(&mut term, &mut screen, &[], &["> |"]);
  paint(
    &mut term,
    &mut screen,
    &["h\r\ni\u{85}"],
    &["a\rb\nc", "t\u{8}u\u{7}v", "z\x1b[2Kq\x1b[1A\x1b7w", "> |"],
  );
  assert_eq!(screen.all(), ["hi", "abc", "tuv", "zq7w", "> |"]);
}

/// Frames that keep the writer's contract (rows fitted to the width,
/// a block never inside another) are drawn by their own update or
/// their full redraw: never resynced, never rejected. This holds across
/// resizes, releases and clears, with history rows, soft-wrapped
/// blocks and wide, combining, emoji, control-character, hyperlink and
/// styled rows.
#[test]
fn frames_that_keep_the_contract_are_always_drawn() {
  use crate::render::soft_wrap::{content, row_wrap, RowWrap};
  use crate::testing::Rng;
  let _global = live_area_lock();
  let bg = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  )
  .bg_style(crate::preferences::theme::ThemeBg::UserMessageBg);
  let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
  for case in 0..200 {
    let (mut w, mut h) = (rng.range(20, 49) as u16, rng.range(3, 42) as u16);
    let mut term = InlineTerminal::new(w, h);
    let mut log = Vec::new();
    for step in 0..60 {
      match rng.below(20) {
        0 => {
          w = rng.range(20, 49) as u16;
          term.set_width(w);
          log.push(format!("width {w}"));
        }
        1 | 2 => {
          h = rng.range(3, 42) as u16;
          term.set_height(h);
          log.push(format!("height {h}"));
        }
        3 => {
          term.release(&mut Vec::new()).unwrap();
          log.push("release".to_string());
        }
        4 => {
          term.clear_live(&mut Vec::new()).unwrap();
          log.push("clear".to_string());
        }
        _ => {}
      }
      let width = usize::from(w);
      let text = |rng: &mut Rng, i: u64, cols: usize| {
        let text = match rng.below(12) {
          0 => String::new(),
          1 => "x".repeat(width + 7),
          2 => format!("中文{i}字宽"),
          3 => format!("e😀{i}"),
          4 => format!("a\rb\n{i}"),
          5 => format!("c\u{301}d\u{200d}e\u{fe0f}{i}"),
          6 => format!("t\tu\u{8}v\u{7}\u{85}{i}"),
          7 => format!("{}中", "y".repeat(width - 1)),
          8 => format!("z\x1b[2Kq\x1b[1A\x1b7\x1b[{i}"),
          9 => format!("\x1b]8;;http://a\x1b\\link{i}"),
          k => format!("l{k}.{i}"),
        };
        crate::render::width::truncate_to_width(&text, cols, "")
      };
      let mut history: Vec<Line> = (0..rng.below(4))
        .map(|i| vec![Span::raw(text(&mut rng, i, width))])
        .collect();
      if rng.below(4) == 0 {
        let at = rng.below(history.len() as u64 + 1) as usize;
        history.splice(at..at, block_then(LINK, width, &[]));
      }
      let n = rng.below(u64::from(h) + 6);
      let mut live: Vec<Line> = (0..n)
        .map(|i| {
          if rng.below(3) == 0 {
            let t = text(&mut rng, i, width - 5);
            vec![Span::styled(format!(" {t} "), bg), Span::styled("   ", bg)]
          } else {
            vec![Span::raw(text(&mut rng, i, width))]
          }
        })
        .collect();
      for _ in 0..rng.below(3) {
        // A block goes between blocks, never inside one.
        let starts: Vec<usize> = (0..=live.len())
          .filter(|&at| {
            live
              .get(at)
              .is_none_or(|row| row_wrap(row) != RowWrap::Continuation)
          })
          .collect();
        let at = starts[rng.below(starts.len() as u64) as usize];
        live.splice(at..at, block_then(LINK, width, &[]));
      }
      let cursor = (n > 0 && rng.below(2) == 0).then(|| LiveCursor {
        row: live.len() - 1,
        col: 2,
      });
      log.push(format!(
        "{w}x{h} history {:?} live {:?} cursor {cursor:?}",
        history
          .iter()
          .map(|row| encode_row(row))
          .collect::<Vec<_>>(),
        live
          .iter()
          .map(|row| (row_wrap(row), encode_row(content(row))))
          .collect::<Vec<_>>()
      ));
      let painted = term
        .paint(
          &mut Vec::new(),
          InlineFrame {
            history: &history,
            live: &live,
            cursor,
          },
        )
        .unwrap();
      assert!(
        matches!(
          painted,
          Painted::Unchanged | Painted::Drawn | Painted::Redrawn
        ),
        "case {case} step {step}: {painted:?}\n{}",
        log.join("\n")
      );
    }
  }
}
