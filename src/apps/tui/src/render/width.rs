use crate::{Line, Span};
use unicode_properties::{
  EmojiStatus, GeneralCategory, GeneralCategoryGroup, UnicodeEmoji, UnicodeGeneralCategory,
};
use unicode_width::UnicodeWidthChar;

mod wrapping;
#[cfg(test)]
mod wrapping_tests;

#[must_use]
pub fn pad_cell(text: &str, width: usize) -> String {
  use unicode_segmentation::UnicodeSegmentation;
  let mut cell = String::new();
  let mut used = 0usize;
  for grapheme in text.graphemes(true) {
    let cell_width = grapheme_width(grapheme);
    if used + cell_width > width {
      break;
    }
    cell.push_str(grapheme);
    used += cell_width;
  }
  cell.push_str(&" ".repeat(width - used));
  cell
}

#[must_use]
pub fn truncate_to_width(text: &str, max_width: usize, ellipsis: &str) -> String {
  use unicode_segmentation::UnicodeSegmentation;
  if max_width == 0 || text.is_empty() {
    return String::new();
  }
  if capped_width(text, max_width.saturating_add(1)) <= max_width {
    return text.to_string();
  }
  let ellipsis_width = str_width(ellipsis);
  if ellipsis_width >= max_width {
    let mut clipped = String::new();
    let mut used = 0usize;
    for grapheme in ellipsis.graphemes(true) {
      let width = grapheme_width(grapheme);
      if used + width > max_width {
        break;
      }
      clipped.push_str(grapheme);
      used += width;
    }
    return clipped;
  }
  let target = max_width - ellipsis_width;
  let mut kept = String::with_capacity(target + ellipsis.len());
  if text
    .as_bytes()
    .get(..=target)
    .is_some_and(|bytes| bytes.iter().copied().all(printable_ascii))
  {
    kept.push_str(&text[..target]);
    kept.push_str(ellipsis);
    return kept;
  }
  let mut used = 0usize;
  for grapheme in text.graphemes(true) {
    let width = grapheme_width(grapheme);
    if used + width > target {
      break;
    }
    kept.push_str(grapheme);
    used += width;
  }
  kept.push_str(ellipsis);
  kept
}

#[must_use]
pub fn truncate_middle(text: &str, max_width: usize, ellipsis: &str) -> String {
  use unicode_segmentation::UnicodeSegmentation;
  if str_width(text) <= max_width {
    return text.to_string();
  }
  let ellipsis_width = str_width(ellipsis);
  if max_width < ellipsis_width + 2 {
    return truncate_to_width(text, max_width, ellipsis);
  }
  let target = max_width - ellipsis_width;
  let tail_budget = target.div_ceil(2);
  let head_budget = target - tail_budget;
  if text.bytes().all(printable_ascii) {
    let mut cut = String::with_capacity(target + ellipsis.len());
    cut.push_str(&text[..head_budget]);
    cut.push_str(ellipsis);
    cut.push_str(&text[text.len() - tail_budget..]);
    return cut;
  }
  let graphemes: Vec<&str> = text.graphemes(true).collect();
  let mut tail_start = graphemes.len();
  let mut tail_used = 0usize;
  while tail_start > 0 {
    let width = grapheme_width(graphemes[tail_start - 1]);
    if tail_used + width > tail_budget {
      break;
    }
    tail_used += width;
    tail_start -= 1;
  }
  let head_budget = head_budget + (tail_budget - tail_used);
  let mut head = String::new();
  let mut head_used = 0usize;
  for grapheme in &graphemes[..tail_start] {
    let width = grapheme_width(grapheme);
    if head_used + width > head_budget {
      break;
    }
    head.push_str(grapheme);
    head_used += width;
  }
  format!("{head}{ellipsis}{}", graphemes[tail_start..].concat())
}

#[must_use]
pub fn char_width(c: char) -> usize {
  match c {
    '\t' => 3,
    c if c.is_ascii() => usize::from(!c.is_ascii_control()),
    c if is_eaw_one_wide_zero(c) => 1,
    c if c.is_control() => 0,
    c => c.width().unwrap_or(0),
  }
}

pub(crate) fn escape_len(s: &str) -> Option<usize> {
  escape_len_with_tabs(s, false)
}

fn escape_len_with_tabs(s: &str, expand_tabs: bool) -> Option<usize> {
  let mut chars = s.char_indices();
  let (_, first) = chars.next()?;
  if first != '\x1b' {
    return None;
  }
  let (_, second) = chars.next()?;
  let mut consumed = 1 + second.len_utf8();
  let mut pending = chars;
  match second {
    '[' => {
      let mut has_intermediate = false;
      for (_, c) in pending.by_ref() {
        let byte = c as u32;
        consumed += c.len_utf8();
        if (0x30..=0x3f).contains(&byte) && !has_intermediate {
          continue;
        }
        if (0x20..=0x2f).contains(&byte) || (expand_tabs && c == '\t') {
          has_intermediate = true;
          continue;
        }
        if (0x40..=0x7e).contains(&byte) {
          return Some(consumed);
        }
        return None;
      }
      None
    }
    ']' | '_' | 'P' | '^' | 'X' => {
      let allow_bel = second == ']' || second == '_';
      while let Some((index, c)) = pending.next() {
        if c == '\x07' && allow_bel {
          return Some(index + 1);
        }
        if c == '\x1b' {
          {
            let Some((after, '\\')) = pending.next() else {
              return None;
            };
            return Some(after + 1);
          }
        }
      }
      None
    }
    _ => None,
  }
}

/// # Panics
#[must_use]
pub fn str_width(s: &str) -> usize {
  capped_width(s, usize::MAX)
}

fn printable_ascii(byte: u8) -> bool {
  (0x20..=0x7e).contains(&byte)
}

pub(crate) fn capped_width(s: &str, cap: usize) -> usize {
  use unicode_segmentation::UnicodeSegmentation;
  let end = s.len().min(cap);
  if s.as_bytes()[..end].iter().copied().all(printable_ascii) {
    return end;
  }
  if let Some(width) = cached_width(s) {
    return width.min(cap);
  }
  let mut width = 0usize;
  let mut rest = s;
  while width < cap && !rest.is_empty() {
    if let Some(len) = escape_len_with_tabs(rest, true) {
      rest = &rest[len..];
      continue;
    }
    let remaining = cap - width;
    let ascii = rest
      .bytes()
      .take(remaining)
      .take_while(|&b| printable_ascii(b))
      .count();
    if ascii == remaining {
      return cap;
    }
    if ascii > 1 {
      width += ascii - 1;
      rest = &rest[ascii - 1..];
    }
    let Some(g) = rest.graphemes(true).next() else {
      break;
    };
    let start = s.len() - rest.len();
    width = width.saturating_add(measured_grapheme_width(s, start, g));
    rest = &rest[g.len()..];
  }
  if rest.is_empty() {
    cache_width(s, width);
  }
  width.min(cap)
}

fn measured_grapheme_width(text: &str, start: usize, g: &str) -> usize {
  use unicode_segmentation::UnicodeSegmentation;
  if g.len() == 1 {
    return grapheme_width(g);
  }
  let end = start + g.len();
  let left = usize::from(text[..start].ends_with('\t'));
  let right = usize::from(text[end..].starts_with('\t'));
  if left + right == 0 {
    return grapheme_width(g);
  }
  let padded = text[start - left..end + right].replace('\t', " ");
  let cells: usize = padded.graphemes(true).map(grapheme_width).sum();
  cells - left - right
}

#[cfg(test)]
fn measure_width(s: &str) -> usize {
  use unicode_segmentation::UnicodeSegmentation;
  let expanded = s.replace('\t', "   ");
  let mut rest = expanded.as_str();
  let mut width = 0;
  while let Some(g) = rest.graphemes(true).next() {
    if let Some(len) = escape_len(rest) {
      rest = &rest[len..];
    } else {
      width += grapheme_width(g);
      rest = &rest[g.len()..];
    }
  }
  width
}

const WIDTH_CACHE_SLOTS: usize = 64;
const WIDTH_CACHE_KEY: usize = 64;

#[derive(Clone, Copy)]
struct WidthCacheSlot {
  key: [u8; WIDTH_CACHE_KEY],
  len: usize,
  width: usize,
}

impl WidthCacheSlot {
  const EMPTY: Self = Self {
    key: [0; WIDTH_CACHE_KEY],
    len: 0,
    width: 0,
  };

  fn matches(&self, bytes: &[u8]) -> bool {
    self.len != 0 && self.len == bytes.len() && &self.key[..self.len] == bytes
  }

  fn store(&mut self, bytes: &[u8], width: usize) {
    self.key[..bytes.len()].copy_from_slice(bytes);
    self.len = bytes.len();
    self.width = width;
  }
}

thread_local! {
  static WIDTH_CACHE: std::cell::RefCell<[WidthCacheSlot; WIDTH_CACHE_SLOTS]> =
    std::cell::RefCell::new(std::array::from_fn(|_| WidthCacheSlot::EMPTY));
}

fn width_cache_index(bytes: &[u8]) -> usize {
  let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
  for &byte in bytes {
    hash ^= u64::from(byte);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
  }
  (hash as usize) & (WIDTH_CACHE_SLOTS - 1)
}

fn cached_width(s: &str) -> Option<usize> {
  let bytes = s.as_bytes();
  if bytes.is_empty() || bytes.len() > WIDTH_CACHE_KEY {
    return None;
  }
  WIDTH_CACHE.with(|cache| {
    let cache = cache.borrow();
    let slot = &cache[width_cache_index(bytes)];
    slot.matches(bytes).then_some(slot.width)
  })
}

fn cache_width(s: &str, width: usize) {
  let bytes = s.as_bytes();
  if bytes.is_empty() || bytes.len() > WIDTH_CACHE_KEY {
    return;
  }
  WIDTH_CACHE.with(|cache| {
    let mut cache = cache.borrow_mut();
    cache[width_cache_index(bytes)].store(bytes, width);
  });
}

fn is_invisible(c: char) -> bool {
  c.is_control() || (c.width().unwrap_or(0) == 0 && !is_eaw_one_wide_zero(c))
}

fn is_mark(c: char) -> bool {
  c.general_category_group() == GeneralCategoryGroup::Mark
}

fn is_eaw_one_wide_zero(c: char) -> bool {
  matches!(
      c,
      '\u{ff9e}' | '\u{ff9f}'
          | '\u{1161}'..='\u{11ff}'
          | '\u{d7b0}'..='\u{d7c6}'
          | '\u{d7cb}'..='\u{d7fb}'
          | '\u{111c2}'..='\u{111c3}'
          | '\u{11a84}'..='\u{11a89}'
          | '\u{0d4e}'
          | '\u{a8fa}'
          | '\u{1193f}'
          | '\u{11941}'
          | '\u{11a3a}'
          | '\u{11d46}'
          | '\u{11f02}'
  )
}

fn is_zero_class_char(c: char) -> bool {
  is_invisible(c) || is_mark(c) || c == '\u{115f}'
}

fn is_leading_nonprinting(c: char) -> bool {
  is_zero_class_char(c) || c.general_category() == GeneralCategory::Format
}

fn is_emoji_presentation(c: char) -> bool {
  matches!(
    c.emoji_status(),
    EmojiStatus::EmojiPresentation
      | EmojiStatus::EmojiPresentationAndModifierBase
      | EmojiStatus::EmojiPresentationAndEmojiComponent
      | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
  )
}

pub(crate) fn grapheme_width(g: &str) -> usize {
  if g == "\t" {
    return 3;
  }
  if let [byte] = g.as_bytes() {
    return usize::from(!byte.is_ascii_control());
  }
  let mut chars = g.chars();
  let Some(first) = chars.next() else {
    return 0;
  };
  if is_zero_class_char(first) && chars.clone().all(is_zero_class_char) {
    return 0;
  }
  if ('\u{1f1e6}'..='\u{1f1ff}').contains(&first) {
    return 2;
  }
  if chars.next().is_some() && is_rgi_emoji_cluster(first, g) {
    return 2;
  }
  if is_emoji_presentation(first) {
    return 2;
  }
  let base = g.trim_start_matches(is_leading_nonprinting);
  let Some(base_c) = base.chars().next() else {
    return 0;
  };
  let mut w = char_width(base_c);
  for c in g.chars().skip(1) {
    if ('\u{ff00}'..='\u{ffef}').contains(&c) {
      w += char_width(c);
    } else if c == '\u{0e33}' || c == '\u{0eb3}' {
      w += 1;
    }
  }
  w
}

fn is_rgi_emoji_cluster(first: char, g: &str) -> bool {
  let skin_tone = |c: char| ('\u{1f3fb}'..='\u{1f3ff}').contains(&c);
  let keycap_base = |c: char| c.is_ascii_digit() || c == '#' || c == '*';
  if g.contains('\u{200d}') {
    return g.split('\u{200d}').all(|part| {
      part
        .chars()
        .find(|c| !is_invisible(*c))
        .is_some_and(|base| base.is_emoji_char() || skin_tone(base))
    });
  }
  if g.contains('\u{fe0f}') {
    return first.is_emoji_char() || keycap_base(first);
  }
  first.is_emoji_char() && g.chars().skip(1).all(|c| skin_tone(c) || is_invisible(c))
}
#[must_use]
pub fn line_width(line: &[Span]) -> usize {
  line.iter().map(|s| str_width(&s.content)).sum()
}

#[must_use]
pub fn is_whitespace_char(c: char) -> bool {
  c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace())
}

const PUNCTUATION: &str = "(){}[]<>.,;:'\"!?+-=*/\\|&%^$#@~`";

#[must_use]
pub fn is_punctuation_char(c: char) -> bool {
  PUNCTUATION.contains(c)
}

#[must_use]
pub fn normalize_terminal_output(s: &str) -> std::borrow::Cow<'_, str> {
  let has_thai_lao_am = s.contains('\u{0e33}') || s.contains('\u{0eb3}');
  if !has_thai_lao_am && !s.contains('\t') {
    return std::borrow::Cow::Borrowed(s);
  }
  let mut out = String::with_capacity(s.len() + 8);
  for c in s.chars() {
    match c {
      '\u{0e33}' => out.push_str("\u{0e4d}\u{0e32}"),
      '\u{0eb3}' => out.push_str("\u{0ecd}\u{0eb2}"),
      '\t' => out.push_str("   "),
      c => out.push(c),
    }
  }
  std::borrow::Cow::Owned(out)
}

#[must_use]
pub fn pad_line(mut line: Line, width: usize) -> Line {
  let w = line_width(&line);
  if w < width {
    line.push(Span::raw(" ".repeat(width - w)));
  }
  line
}

/// # Panics
#[must_use]
pub fn truncate_line(line: &Line, max_width: usize, ellipsis: &str) -> Line {
  let mut remaining = max_width;
  if line.iter().all(|span| {
    let width = capped_width(&span.content, remaining.saturating_add(1));
    if width > remaining {
      return false;
    }
    remaining -= width;
    true
  }) {
    return line.clone();
  }
  let ellipsis_width = str_width(ellipsis);
  let budget = max_width.saturating_sub(ellipsis_width);
  let mut out: Line = Vec::new();
  let mut used = 0usize;
  'outer: for span in line {
    let mut rest = span.content.as_str();
    while !rest.is_empty() {
      if let Some(len) = escape_len(rest) {
        for c in rest[..len].chars() {
          push_char(&mut out, span.style, c);
        }
        rest = &rest[len..];
        continue;
      }
      let c = rest.chars().next().expect("non-empty rest");
      let w = char_width(c);
      if used + w > budget {
        break 'outer;
      }
      push_char(&mut out, span.style, c);
      used += w;
      rest = &rest[c.len_utf8()..];
    }
  }
  if !ellipsis.is_empty() {
    out.push(Span::styled(
      ellipsis.to_string(),
      ellipsis_span_style(line),
    ));
  }
  out
}

fn ellipsis_span_style(line: &Line) -> crate::render::style::Style {
  line.last().map_or_default(|s| s.style)
}

fn push_char(out: &mut Line, style: crate::render::style::Style, c: char) {
  if let Some(last) = out.last_mut() {
    if last.style == style {
      last.content.push(c);
      return;
    }
  }
  out.push(Span::styled(c.to_string(), style));
}

#[must_use]
pub fn wrap_line(line: &Line, width: usize) -> Vec<Line> {
  wrapping::render(line, width)
}

#[must_use]
pub fn wrap_text(text: &str, width: usize) -> Vec<Line> {
  let mut out: Vec<Line> = Vec::new();
  for para in text.split('\n') {
    let line: Line = vec![Span::raw(para.to_string())];
    out.extend(wrap_line(&line, width));
  }
  out
}

#[must_use]
pub fn slice_line_by_column(line: &Line, start: usize, length: usize) -> Line {
  slice_line_by_column_strict(line, start, length, false)
}

/// # Panics
#[must_use]
pub fn slice_line_by_column_strict(line: &Line, start: usize, length: usize, strict: bool) -> Line {
  use unicode_segmentation::UnicodeSegmentation;
  let mut out: Line = Vec::new();
  let mut col = 0usize;
  let end = start.saturating_add(length);
  'outer: for span in line {
    let mut rest = span.content.as_str();
    while !rest.is_empty() {
      if let Some(len) = escape_len(rest) {
        rest = &rest[len..];
        continue;
      }
      let g = rest.graphemes(true).next().expect("non-empty rest");
      let w = grapheme_width(g);
      let in_range = col >= start && col < end;
      let fits = !strict || col + w <= end;
      if in_range && fits {
        for c in g.chars() {
          push_char(&mut out, span.style, c);
        }
      }
      col += w;
      rest = &rest[g.len()..];
      if col >= end {
        break 'outer;
      }
    }
  }
  out
}

#[cfg(test)]
mod tests;

#[test]
// deliberate decomposed/non-NFC fixtures: the width engine must measure the raw sequences
#[allow(clippy::unicode_not_nfc)]
fn str_width_matches_ts_golden_corpus() {
  let cases: Vec<(&str, usize)> = vec![
    ("你好世界，这是一段很长的中文文本", 32),
    ("日本語 テキスト は 長い 長い 長い", 33),
    ("hello 안녕하세요 world 안녕", 27),
    ("👨‍👩‍👧‍👦 family 🇯🇵 flag #️⃣ keycap 👍🏽 skin", 35),
    ("café café café combining tail", 29),
    ("Thai: ทดสอบการทำงานำ and Lao: ທົດສອບຳ", 36),
    ("zero\u{200b}-width \u{feff} zwj\u{200d}seq tail", 23),
    ("─━┏━┓ wide box chars ┗━┛", 24),
    ("🇺 isolated regional", 20),
    ("ｶｷｸ halfwidth カﾞキﾟ marks", 26),
    ("ａｂｃ fullwidth ＡＢＣ latin", 29),
    ("ambiguous: ± √ α β ∂ Ω ○ ◇", 26),
    ("trailing marks: á̂ b́", 19),
    ("mixed 你áb😊你áb😊", 18),
    ("ＴＡＢ\u{9}text", 13),
    ("你好 abc", 8),
    ("🄰 enclosed", 10),
    ("㍿ ligature", 11),
    ("각 jamo sequence", 16),
    ("🇯🇵🇺🇸 flags adjacency", 20),
    ("é::́ split cluster", 17),
    (" leading space", 14),
  ];
  for (text, expected) in cases {
    assert_eq!(str_width(text), expected, "width mismatch for {text:?}");
  }
}

#[test]
fn normalize_terminal_output_matches_ts_goldens() {
  let cases: Vec<(&str, &str)> = vec![
    (
      "Thai: ทดสอบการทำงานำ and Lao: ທົດສອບຳ",
      "Thai: ทดสอบการทํางานํา and Lao: ທົດສອບໍາ",
    ),
    ("ＴＡＢ\u{9}text", "ＴＡＢ   text"),
  ];
  for (input, expected) in cases {
    assert_eq!(
      normalize_terminal_output(input),
      expected,
      "normalize mismatch for {input:?}"
    );
  }
  assert_eq!(normalize_terminal_output("plain ascii"), "plain ascii");
}

#[test]
fn slice_line_by_column_is_grapheme_level() {
  let line: Line = vec![Span::raw("a你b👨‍👩‍👧‍👦c".to_string())];
  let slice = slice_line_by_column(&line, 0, 5);
  let text: String = slice.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(
    text,
    "a你b\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}"
  );
  let slice = slice_line_by_column_strict(&line, 0, 5, true);
  let text: String = slice.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(text, "a你b");
  let slice = slice_line_by_column(&line, 5, 5);
  let text: String = slice.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(text, "c");
  let marked: Line = vec![Span::raw("e\u{301}f".to_string())];
  let slice = slice_line_by_column(&marked, 0, 1);
  let text: String = slice.iter().map(|s| s.content.as_str()).collect();
  assert_eq!(text, "e\u{301}");
}
#[cfg(test)]
mod uni4_probe_tests;

#[test]
fn capped_prefix_does_not_cache_partial_width() {
  let text = "界\x1b[32mabc\x1b[0m\t終";
  for cap in [1, 2, 4, 5, 6, 8] {
    assert_eq!(capped_width(text, cap), cap);
    assert_eq!(cached_width(text), None);
  }
  assert_eq!(capped_width(text, 9), 9);
  assert_eq!(str_width(text), 10);
  assert_eq!(cached_width(text), Some(10));
}

#[test]
fn capped_tabs_match_expansion_across_graphemes_and_escapes() {
  let text = "\u{111c2}\t\u{0e33}\t\u{ff9e}\x1b[1\tm界\x1b]title\t\x07\tA".repeat(3);
  let expected = measure_width(&text);
  for cap in 0..=expected + 1 {
    assert_eq!(capped_width(&text, cap), expected.min(cap), "cap {cap}");
  }
}
