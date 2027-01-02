use super::*;

fn range(start_line: u64, end_line: Option<u64>) -> LineRange {
  LineRange {
    start_line,
    end_line,
  }
}

#[test]
fn parses_range_forms_and_merges() {
  assert_eq!(
    parse_selector(Some("L5..L7,1-2,3,10+2")).unwrap(),
    Selector::Lines {
      ranges: vec![range(1, None)],
      raw: false
    }
  );
  assert_eq!(
    parse_selector(Some("1-2,3-5,20+3")).unwrap(),
    Selector::Lines {
      ranges: vec![range(1, Some(5)), range(20, Some(22))],
      raw: false
    }
  );
  assert_eq!(
    parse_selector(Some("raw:50-100")).unwrap(),
    Selector::Lines {
      ranges: vec![range(50, Some(100))],
      raw: true
    }
  );
  assert_eq!(parse_selector(Some("RAW")).unwrap(), Selector::Raw);
  assert_eq!(parse_selector(None).unwrap(), Selector::Whole);
}

#[test]
fn rejects_zero_lines_reversed_ranges_and_empty_counts() {
  for selector in ["0", "9-3", "4+0"] {
    assert!(parse_selector(Some(selector)).is_err(), "{selector}");
  }
}

#[test]
fn splits_trailing_selectors_only() {
  let split = |raw| {
    let SplitPath { path, selector } = split_path_and_selector(raw);
    (path, selector)
  };
  assert_eq!(split("src/a.rs:50-120"), ("src/a.rs", Some("50-120")));
  assert_eq!(split("src/a.rs:raw:10-20"), ("src/a.rs", Some("raw:10-20")));
  assert_eq!(split("src/a.rs:10-20:raw"), ("src/a.rs", Some("10-20:raw")));
  assert_eq!(split("src/a.rs"), ("src/a.rs", None));
  assert_eq!(split("C:dir"), ("C:dir", None));
}
