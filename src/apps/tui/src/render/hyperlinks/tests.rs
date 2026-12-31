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
  // Printable fragments stay untouched, byte-identical to TS.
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
    Span::raw(crate::terminal::osc133::ZONE_START),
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
  assert_eq!(
    crate::interaction::app::plain_row(&vec![
      Span::raw(crate::terminal::osc133::ZONE_START),
      Span::raw("é\x1b[32m\x1b]8;;url\x07東京\x1b]8;;\x07\x1b[0m"),
      Span::raw("\x1b]8;;unterminated"),
      Span::raw("end\x07"),
    ]),
    "é\x1b[32m東京\x1b[0m\x1b]8;;unterminatedend\x07"
  );
}
