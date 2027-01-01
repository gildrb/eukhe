use super::*;

/// The gate and a view reach the compiled core: a UTF-16 file is
/// refused; a read at 4-5 of a 9-line file shows 3-8 and the notice of
/// line 9.
#[test]
fn gate_and_view_reach_the_core() {
  let utf16 = Facts {
    raw: false,
    utf8: false,
    utf16: true,
    nul: false,
  };
  assert_eq!(gate(utf16), Gate::NotUtf8);
  let text = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
  let range = LineRange {
    start_line: 4,
    end_line: Some(5),
  };
  let selector = Selector::Lines {
    ranges: vec![range],
    raw: false,
  };
  assert_eq!(
    view(&selector, true, false, text.split('\n').count(), true),
    View {
      total: 9,
      raw: false,
      spans: vec![Span {
        start: 3,
        end: 8,
        gap: false
      }],
      notes: vec![Note::Remain { count: 1, next: 9 }],
      tag: true
    }
  );
}

/// Ranges given backwards or overlapping get a gap marker between their
/// spans; adjacent ranges get none (the old rule marked only a span
/// that started past the one before).
#[test]
fn a_span_that_does_not_follow_the_one_before_gets_a_gap_marker() {
  let text = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
  let range = |start_line, end| LineRange {
    start_line,
    end_line: Some(end),
  };
  let span = |start, end, gap| Span { start, end, gap };
  let spans = |ranges: Vec<LineRange>| {
    let selector = Selector::Lines { ranges, raw: false };
    view(&selector, true, false, text.split('\n').count(), true).spans
  };
  assert_eq!(
    [
      spans(vec![range(5, 6), range(1, 2)]),
      spans(vec![range(1, 5), range(3, 6)]),
      spans(vec![range(1, 2), range(3, 4)]),
    ],
    [
      vec![span(5, 6, false), span(1, 2, true)],
      vec![span(1, 5, false), span(3, 6, true)],
      vec![span(1, 2, false), span(3, 4, false)],
    ]
  );
}

#[test]
fn compact_pages_match_projected_rows_at_file_boundaries() {
  for text in [
    "",
    "\u{FEFF}",
    "\n",
    "\r\n",
    "a",
    "a\nb",
    "a\r\nb\r\n",
    "a\n\n",
  ] {
    let lines = Projection::of(text);
    for spec in [
      None,
      Some("raw"),
      Some("1-1"),
      Some("2"),
      Some("1-1,3-4:raw"),
    ] {
      let selector = super::super::selector::parse_selector(spec).unwrap();
      for (utf8, over) in [(true, false), (true, true), (false, true)] {
        let projected = decide(
          Entry::DocRows,
          |request| {
            request.tag(1);
            put_selector(request, &selector);
            request.bool(utf8).bool(over);
            lines.put(request);
          },
          read_view,
        );
        assert_eq!(
          view(
            &selector,
            utf8,
            over,
            text.split('\n').count(),
            text.ends_with('\n')
          ),
          projected,
          "{text:?} {spec:?}"
        );
      }
    }
  }
}
