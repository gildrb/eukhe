use super::*;

#[test]
fn word_wrap_chunks() {
  let chunks = word_wrap_line("hello world this wraps", 10, None);
  for c in &chunks {
    assert!(str_width(&c.text) <= 10, "chunk too wide: {:?}", c.text);
  }
  let joined: String = chunks.iter().map(|c| c.text.as_str()).collect::<String>();
  assert_eq!(joined, "hello world this wraps");
}

#[test]
fn cjk_wider_than_editor_does_not_panic() {
  let line = "你好世界，这是一段很长的中文文本，超过了编辑器的宽度，会触发换行逻辑。";
  let chunks = word_wrap_line(line, 10, None);
  let joined: String = chunks.iter().map(|c| c.text.as_str()).collect();
  assert_eq!(joined, line);
  for c in &chunks {
    assert!(str_width(&c.text) <= 10, "chunk too wide: {:?}", c.text);
  }
}

#[test]
fn oversized_lone_grapheme_wraps_without_recursion() {
  let chunks = word_wrap_line("你", 1, None);
  assert_eq!(
    chunks,
    vec![TextChunk {
      text: "你".into(),
      start_index: 0,
      end_index: 1
    }]
  );
  // Mixed line: each segment gets its own (oversized) chunk.
  let mixed = word_wrap_line("a你b", 1, None);
  assert_eq!(
    mixed,
    vec![
      TextChunk {
        text: "a".into(),
        start_index: 0,
        end_index: 1
      },
      TextChunk {
        text: "你".into(),
        start_index: 1,
        end_index: 2
      },
      TextChunk {
        text: "b".into(),
        start_index: 2,
        end_index: 3
      },
    ]
  );
  // A multi-grapheme atomic segment still re-wraps at grapheme
  // granularity (the TS recursion path, pinned to the binary).
  let marker = "[image #12]";
  let chunks = word_wrap_line(
    marker,
    8,
    Some(vec![Segment {
      segment: marker.to_string(),
      index: 0,
    }]),
  );
  assert_eq!(
    chunks,
    vec![
      TextChunk {
        text: "[image ".into(),
        start_index: 0,
        end_index: 7
      },
      TextChunk {
        text: "#12]".into(),
        start_index: 7,
        end_index: 11
      },
    ]
  );
}

fn assert_wraps_back_to_source(line: &str, max_width: usize) -> Vec<TextChunk> {
  let chunks = word_wrap_line(line, max_width, None);
  let joined: String = chunks.iter().map(|c| c.text.as_str()).collect();
  assert_eq!(
    joined, line,
    "chunks must concatenate to the source line (width {max_width})"
  );
  for c in &chunks {
    assert!(
      str_width(&c.text) <= max_width,
      "chunk too wide ({:?}, width {} > {max_width})",
      c.text,
      str_width(&c.text)
    );
  }
  // Chunk bounds are char-scalar offsets in the editor cursor model.
  let line_chars = line.chars().count();
  for c in &chunks {
    assert!(c.start_index <= c.end_index);
    assert!(c.end_index <= line_chars);
    assert_eq!(
      c.text,
      line
        .chars()
        .skip(c.start_index)
        .take(c.end_index - c.start_index)
        .collect::<String>(),
      "chunk bounds must be char offsets"
    );
  }
  chunks
}

#[test]
fn wide_and_zero_width_graphemes_wrap() {
  // CJK (width 2) wrapping with word backtracking across spaces.
  assert_wraps_back_to_source("日本語 テキスト は 長い 長い 長い", 6);
  // Hangul syllables mixed with ASCII words.
  assert_wraps_back_to_source("hello 안녕하세요 world 안녕", 7);
  // Emoji (width 2) ZWJ family and flags: single graphemes, wider than
  // the width-3 budget forces grapheme-granular breaks mid-line.
  assert_wraps_back_to_source("word 👨‍👩‍👧‍👦 word 🇯🇵 end", 3);
  // Combining marks: e + U+0301 is one grapheme of two chars.
  assert_wraps_back_to_source("cafe\u{301} cafe\u{301} cafe\u{301} tail", 4);
  assert_wraps_back_to_source("カ\u{ff9e}キ\u{ff9e}ク\u{ff9e}ケ\u{ff9e}", 3);
  // A single grapheme wider than the viewport re-wraps visually.
  let chunks = assert_wraps_back_to_source("👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦", 5);
  assert!(chunks.len() >= 2);
  // Zero-width joiner inside clusters vs plain long ASCII words.
  assert_wraps_back_to_source("aaaaaaaaaa\u{200d}bbbbbbbbbb ccc", 5);
}

#[test]
fn wrap_indices_track_char_offsets_for_cjk() {
  // The editor cursor model is char-based, so chunk bounds must be
  // char offsets, not byte offsets or grapheme ordinals.
  let line = "ab你好 cd";
  let chunks = word_wrap_line(line, 4, None);
  let joined: String = chunks.iter().map(|c| c.text.as_str()).collect();
  assert_eq!(joined, line);
  let mut expected_start = 0usize;
  for c in &chunks {
    assert_eq!(c.start_index, expected_start);
    expected_start = c.end_index;
  }
  assert_eq!(expected_start, line.chars().count());
}

#[test]
fn marker_segmentation_with_non_ascii_prefix() {
  // segment_with_markers must index markers in the same space as the
  // grapheme segments it merges them into.
  let segs = segment_with_markers("前[paste #1 +2 lines]后", &|_| true);
  assert_eq!(segs.len(), 3);
  assert_eq!(segs[0].segment, "前");
  assert_eq!(segs[0].index, 0);
  assert_eq!(segs[1].segment, "[paste #1 +2 lines]");
  assert_eq!(segs[1].index, 1);
  assert_eq!(segs[2].segment, "后");
  assert_eq!(segs[2].index, 20); // 1 char prefix + 19-char marker

  let line = "(prefix)[image #1](suffix)";
  let chunks = assert_wraps_back_to_source(line, 6);
  assert!(chunks.len() > 1);
}

/// Deterministic mixed-width fuzz corpus: every string must wrap without
/// panicking, concatenate back to the source, respect the width budget,
/// and keep chunk bounds on char boundaries at every editor width.
#[test]
fn fuzz_mixed_width_wrap() {
  let alphabets: [&str; 8] = [
    "ab cd ef gh ",                // ascii words/spaces
    "あいうえお、",                // CJK width 2 + punctuation
    "한국어 텍스트",               // Hangul
    "🎉🎊✨",                      // emoji
    "👨‍👩‍👧‍👦🇺🇸",                        // multi-char grapheme clusters
    "e\u{301}\u{302}x y\u{301}z ", // combining marks
    "\u{200b}\u{feff} zw\u{200d}", // zero-width chars
    "\r\n ",                       // control/whitespace
  ];
  let mut seed: u64 = 0x2f7f_e921_8843_1a55;
  let mut rng = move || {
    // xorshift64*
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    seed.wrapping_mul(0x2545_f491_4f6c_dd1d)
  };
  for _case in 0..600 {
    let len = (rng() % 40 + 1) as usize;
    let mut line = String::new();
    for _ in 0..len {
      let alphabet = alphabets[(rng() % alphabets.len() as u64) as usize];
      let bytes = alphabet.as_bytes();
      // Pick a random (possibly non-boundary) cut; the next char
      // boundary keeps the pushed substring well-formed.
      let cut = (rng() as usize) % bytes.len();
      let next_boundary = alphabet
        .char_indices()
        .map(|(b, _)| b)
        .find(|b| b > &cut)
        .unwrap_or(alphabet.len());
      line.push_str(&alphabet[..next_boundary]);
    }
    for width in 2..=12 {
      assert_wraps_back_to_source(&line, width);
    }
    // Also via the marker-aware segmentation path (markers absent,
    // so this exercises the plain-grapheme segment branch).
    let segments = segment_with_markers(&line, &|_| false);
    let chunks = word_wrap_line(&line, 5, Some(segments));
    let joined: String = chunks.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(joined, line);
    for c in &chunks {
      assert!(str_width(&c.text) <= 5, "chunk too wide: {:?}", c.text);
    }
  }
}

/// Golden wrap cases generated from the TS `wordWrapLine` (the installed
/// parity ground truth, editor.ts:119) over the lane's Unicode corpus --
/// CJK, emoji + ZWJ, flags, combining marks, halfwidth voicing marks,
/// zero-width joiners, and marker-bearing text (plain-grapheme
/// segmentation: marker merging belongs to the callers that pass
/// `Some(segments)`). Chunk bounds are char-scalar offsets (the TS
/// values are UTF-16 code units; converted 1:1 at grapheme boundaries).
/// One golden wrap case: the line, the viewport width, and the expected
/// chunk sequence (text + char-scalar bounds).
type WrapCase<'a> = (&'a str, usize, Vec<(&'a str, usize, usize)>);

#[test]
fn word_wrap_matches_ts_golden_corpus() {
  let cases: Vec<WrapCase> = vec![
    (
      "你好世界，这是一段很长的中文文本，会触发换行逻辑。",
      10,
      vec![
        ("你好世界，", 0, 5),
        ("这是一段很", 5, 10),
        ("长的中文文", 10, 15),
        ("本，会触发", 15, 20),
        ("换行逻辑。", 20, 25),
      ],
    ),
    (
      "日本語 テキスト は 長い 長い 長い",
      6,
      vec![
        ("日本語", 0, 3),
        (" ", 3, 4),
        ("テキス", 4, 7),
        ("ト は ", 7, 11),
        ("長い ", 11, 14),
        ("長い ", 14, 17),
        ("長い", 17, 19),
      ],
    ),
    (
      "hello 안녕하세요 world 안녕",
      7,
      vec![
        ("hello ", 0, 6),
        ("안녕하", 6, 9),
        ("세요 ", 9, 12),
        ("world ", 12, 18),
        ("안녕", 18, 20),
      ],
    ),
    (
      "word 👨‍👩‍👧‍👦 word 🇯🇵 end",
      3,
      vec![
        ("wor", 0, 3),
        ("d ", 3, 5),
        ("👨‍👩‍👧‍👦 ", 5, 13),
        ("wor", 13, 16),
        ("d ", 16, 18),
        ("🇯🇵 ", 18, 21),
        ("end", 21, 24),
      ],
    ),
    (
      "café café café tail",
      4,
      vec![
        ("café", 0, 4),
        (" ", 4, 5),
        ("café", 5, 9),
        (" ", 9, 10),
        ("café", 10, 14),
        (" ", 14, 15),
        ("tail", 15, 19),
      ],
    ),
    (
      "カﾞキﾞクﾞケﾞ",
      3,
      vec![("カﾞ", 0, 2), ("キﾞ", 2, 4), ("クﾞ", 4, 6), ("ケﾞ", 6, 8)],
    ),
    (
      "aaaaaaaaaa‍bbbbbbbbbb ccc",
      5,
      vec![
        ("aaaaa", 0, 5),
        ("aaaaa‍", 5, 11),
        ("bbbbb", 11, 16),
        ("bbbbb", 16, 21),
        (" ccc", 21, 25),
      ],
    ),
    (
      "ab你好 cd",
      4,
      vec![("ab你", 0, 3), ("好 ", 3, 5), ("cd", 5, 7)],
    ),
    (
      "(prefix)[image #1](suffix)",
      6,
      vec![
        ("(prefi", 0, 6),
        ("x)[ima", 6, 12),
        ("ge ", 12, 15),
        ("#1](su", 15, 21),
        ("ffix)", 21, 26),
      ],
    ),
    (
      "前[paste #1 +2 lines]后",
      6,
      vec![
        ("前[pas", 0, 5),
        ("te #1 ", 5, 11),
        ("+2 ", 11, 14),
        ("lines]", 14, 20),
        ("后", 20, 21),
      ],
    ),
    (
      "plain ascii wrapping sanity check",
      8,
      vec![
        ("plain ", 0, 6),
        ("ascii ", 6, 12),
        ("wrapping", 12, 20),
        (" sanity ", 20, 28),
        ("check", 28, 33),
      ],
    ),
  ];
  for (line, max_width, expected) in cases {
    let chunks = word_wrap_line(line, max_width, None);
    let got: Vec<(&str, usize, usize)> = chunks
      .iter()
      .map(|c| (c.text.as_str(), c.start_index, c.end_index))
      .collect();
    assert_eq!(
      got, expected,
      "wrap mismatch for {line:?} at width {max_width}"
    );
  }
}

/// The marker scan matches the TS regex grammars exactly (editor.ts:44
/// segmentWithMarkers): a loose `[paste #1 junk]` head with a VALID id
/// is NOT atomic (`PASTE_MARKER_REGEX` rejects it), and a miss advances
/// one char so `[[paste #1]]` keeps the INNER marker (matchAll
/// semantics), never skipping to the first `]`.
#[test]
fn marker_scan_matches_the_ts_regex_grammar() {
  // Loose paste head: valid id, rejected by the strict grammar.
  let segs = segment_with_markers("[paste #1 junk]", &|_| true);
  assert_eq!(segs.len(), 15, "the loose head must not be atomic");
  // Loose image head: same rejection.
  let segs = segment_with_markers("[image #1 junk]", &|_| true);
  assert_eq!(segs.len(), 15, "the loose image head must not be atomic");
  // Double bracket: the inner marker stays atomic (matchAll finds it
  // at the second `[`); the outer brackets stay plain graphemes.
  let segs = segment_with_markers("[[paste #1]]", &|id| id == 1);
  assert_eq!(segs[0].segment, "[");
  assert_eq!(segs[1].segment, "[paste #1]");
  assert_eq!(segs[1].index, 1);
  assert_eq!(segs[2].segment, "]");
  // A miss inside a double-bracketed image marker keeps the inner one.
  let segs = segment_with_markers("[[image #1]]", &|_| false);
  assert_eq!(
    segs[1].segment, "[image #1]",
    "inner image marker is atomic"
  );
  // Invalid paste id: never atomic even with the strict grammar.
  let segs = segment_with_markers("x[paste #9]y", &|id| id == 1);
  assert_eq!(segs.len(), 12, "invalid id must not be atomic");
}
#[test]
fn ascii_wrap_matches_ts_golden() {
  let raw = include_str!("../../../../tests/fixtures/ascii-wrap-golden.json");
  let cases: Vec<serde_json::Value> = serde_json::from_str(raw).expect("fixture parses");
  assert!(cases.len() >= 100, "corpus shrank: {}", cases.len());
  for case in &cases {
    let line = case["line"].as_str().expect("line");
    let width = case["width"].as_u64().expect("width") as usize;
    let chunks = word_wrap_line(line, width, None);
    let expected: Vec<&serde_json::Value> =
      case["chunks"].as_array().expect("chunks").iter().collect();
    assert_eq!(
      chunks.len(),
      expected.len(),
      "chunk count diverges for {line:?} @ {width}"
    );
    for (got, want) in chunks.iter().zip(expected.iter()) {
      assert_eq!(
        got.text,
        want["text"].as_str().expect("text"),
        "{line:?} @ {width}"
      );
      assert_eq!(
        got.start_index,
        want["startIndex"].as_u64().expect("start") as usize,
        "{line:?} @ {width}"
      );
      assert_eq!(
        got.end_index,
        want["endIndex"].as_u64().expect("end") as usize,
        "{line:?} @ {width}"
      );
    }
  }
}
