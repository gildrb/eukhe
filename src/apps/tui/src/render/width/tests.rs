use super::*;

#[test]
fn halfwidth_sound_marks_count_one_column() {
  assert_eq!(char_width('\u{FF9E}'), 1);
  assert_eq!(char_width('\u{FF9F}'), 1);
  assert_eq!(str_width("a\u{FF9E}b"), 3);
}

#[test]
fn multi_code_point_clusters_measure_one_cell() {
  // Port of TS `graphemeWidth`: clusters measure whole, not per char.
  assert_eq!(str_width("👨‍👩‍👧‍👦"), 2); // ZWJ family: one 2-col cell
  assert_eq!(str_width("🇯🇵"), 2); // flag pair
  assert_eq!(str_width("🇯"), 2); // isolated regional indicator
  assert_eq!(str_width("café\u{301}"), 4); // combining mark adds nothing
  assert_eq!(str_width("#️⃣"), 2); // keycap
  assert_eq!(str_width("👍🏽"), 2); // skin tone
  assert_eq!(str_width("カ\u{ff9e}"), 3); // katakana + halfwidth mark
  assert_eq!(str_width("\u{feff}"), 0); // zero-width BOM
  assert_eq!(str_width("\u{200d}"), 0); // lone ZWJ
  assert_eq!(str_width("a\u{200d}b"), 2); // ZWJ does not cluster letters
}

#[test]
fn truncate_middle_keeps_head_and_tail() {
  let ellipsis = crate::render::glyphs::ELLIPSIS;
  let name = "Thinking Machines: Inkling (preview)";
  assert_eq!(
    truncate_middle(name, 26, ellipsis),
    "Thinking Ma...ng (preview)"
  );
  assert_eq!(truncate_middle(name, 60, ellipsis), name);
  assert_eq!(truncate_middle(name, 4, ellipsis), "T...");
  // A wide tail grapheme that misses the tail budget leaves its
  // column to the head.
  assert_eq!(
    truncate_middle("abcdef\u{4e2d}\u{4e2d}", 8, ellipsis),
    "abc...\u{4e2d}"
  );
}

#[test]
fn truncate_to_width_keeps_the_ellipsis_inside_the_budget() {
  // Fits: unchanged.
  let ellipsis = crate::render::glyphs::ELLIPSIS;
  assert_eq!(truncate_to_width("hello", 8, ellipsis), "hello");
  assert_eq!(truncate_to_width("", 8, ellipsis), "");
  assert_eq!(truncate_to_width("x", 0, ellipsis), "");
  // The kept prefix leaves room for the ellipsis: 16 + 41 + 3 = 60.
  let recap = format!("running tools - {}", "a".repeat(100));
  assert_eq!(
    truncate_to_width(&recap, 60, ellipsis),
    format!("running tools - {}...", "a".repeat(41))
  );
  // Wide glyphs count their terminal columns: 28 rockets (56) + "..."
  // = 59; a 29th rocket would overflow.
  assert_eq!(
    truncate_to_width(&"\u{1f680}".repeat(40), 60, ellipsis),
    format!("{}...", "\u{1f680}".repeat(28))
  );
  // A budget too small for the ellipsis clips the ellipsis.
  assert_eq!(truncate_to_width("abcdef", 1, ellipsis), ".");
  assert_eq!(truncate_to_width("abcdef", 2, "..."), "..");
  // An empty ellipsis is a hard truncate at the budget.
  assert_eq!(truncate_to_width("abcdef", 4, ""), "abcd");
}

#[test]
fn clipping_keeps_graphemes_across_printable_runs_and_escapes() {
  let text = "path/1\u{fe0f}\u{20e3}/a\u{301}bc";
  assert_eq!(str_width(text), 11);
  assert_eq!(truncate_to_width(text, 6, ""), "path/");
  assert_eq!(
    truncate_to_width(text, 9, ""),
    "path/1\u{fe0f}\u{20e3}/a\u{301}"
  );
  assert_eq!(str_width("src/\x1b[32mexample\x1b[0m.rs"), 14);
  assert_eq!(
    truncate_to_width("src/\x1b[32mhi\x1b[0m", 6, "..."),
    "src/\x1b[32mhi\x1b[0m"
  );
}

#[test]
fn capped_width_cache_matches_direct_measurement() {
  let long = format!("{}界", "a".repeat(WIDTH_CACHE_KEY));
  let inputs = [
    "café\u{301}",
    "src/\x1b[32mexample\x1b[0m.rs",
    "a\tb",
    "👨‍👩‍👧‍👦 family 🇯🇵",
    "αβγδε",
    long.as_str(),
  ];
  for input in inputs {
    let expected = measure_width(input);
    for cap in [0, 1, 2, 5, expected, expected + 1, usize::MAX] {
      for _ in 0..3 {
        assert_eq!(
          capped_width(input, cap),
          expected.min(cap),
          "{input:?} cap {cap}"
        );
      }
    }
  }
}
