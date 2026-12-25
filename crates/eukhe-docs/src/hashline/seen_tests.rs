use super::*;

#[test]
fn runs_merge_consecutive_lines() {
  let lines = BTreeSet::from([1, 2, 3, 7, 9, 10, u32::MAX]);
  assert_eq!(
    runs(&lines, &[1, u32::MAX]),
    [
      Run { lo: 1, hi: 3 },
      Run { lo: 7, hi: 7 },
      Run { lo: 9, hi: 10 },
      Run {
        lo: u32::MAX,
        hi: u32::MAX
      },
    ]
  );
  assert_eq!(
    runs(&lines, &[2, 8]),
    [Run { lo: 2, hi: 3 }, Run { lo: 7, hi: 7 }]
  );
  assert_eq!(runs(&lines, &[]), []);
}

#[test]
fn anchors_read_the_width_of_their_line() {
  let text = format!("a\n{}\nééé\n", "x".repeat(600));
  assert_eq!(
    anchors(&text, &[5, 0, 1, 2, 3, 4, 2]),
    [
      Anchor {
        line: 5,
        width: None
      },
      Anchor {
        line: 0,
        width: None
      },
      Anchor {
        line: 1,
        width: Some(1)
      },
      Anchor {
        line: 2,
        width: Some(600)
      },
      Anchor {
        line: 3,
        width: Some(3)
      },
      Anchor {
        line: 4,
        width: Some(0)
      },
      Anchor {
        line: 2,
        width: Some(600)
      },
    ]
  );
}
