use crate::width::{is_whitespace_char, str_width};

/// One layout line produced for rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutLine {
  pub text: String,
  pub has_cursor: bool,
  pub cursor_pos: usize,
  pub source_line: usize,
  pub source_start: usize,
}

/// Visual line mapping entry (logical line + segment bounds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualLine {
  pub logical_line: usize,
  pub start_col: usize,
  pub length: usize,
}

/// A word-wrapping chunk with logical bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChunk {
  pub text: String,
  pub start_index: usize,
  pub end_index: usize,
}

/// Grapheme segment with char-scalar offset, mirroring Intl.Segmenter data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
  pub segment: String,
  pub index: usize,
}

pub(crate) fn graphemes(text: &str) -> Vec<Segment> {
  use unicode_segmentation::UnicodeSegmentation;
  let mut index = 0usize;
  text
    .graphemes(true)
    .map(|g| {
      let seg = Segment {
        segment: g.to_string(),
        index,
      };
      index += g.chars().count();
      seg
    })
    .collect()
}

fn is_paste_marker(seg: &str) -> bool {
  // [paste #N (+L lines | C chars)]
  if !seg.starts_with("[paste #") || !seg.ends_with(']') {
    return false;
  }
  let body = &seg[8..seg.len() - 1];
  let Some((num, rest)) = body.split_once(' ') else {
    return rest_is_empty(body);
  };
  if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
    return false;
  }
  let rest = rest.strip_prefix('+').unwrap_or(rest);
  match rest.split_once(' ') {
    Some((n, "lines")) => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
    Some((n, "chars")) => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
    _ => false,
  }
}

fn rest_is_empty(body: &str) -> bool {
  !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit())
}

fn is_image_marker(seg: &str) -> bool {
  // [image #N]
  parse_image_marker(seg).is_some_and(|len| len == seg.len())
}

#[must_use]
pub fn is_atomic_marker(seg: &str) -> bool {
  is_paste_marker(seg) || is_image_marker(seg)
}

/// Parse the well-formed paste marker heading `s` (TS
/// `PASTE_MARKER_REGEX`): `[paste #<id>]`, `[paste #<id> +<N> lines]`, or
/// `[paste #<id> <N> chars]`. Returns the parsed id and the marker's byte
/// length; a malformed head yields `None`.
pub(crate) fn parse_paste_marker(s: &str) -> Option<(usize, usize)> {
  let rest = s.strip_prefix("[paste #")?;
  let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
  if digits == 0 {
    return None;
  }
  let id: usize = rest[..digits].parse().ok()?;
  let bare = "[paste #".len() + digits + 1;
  if rest[digits..].starts_with(']') {
    return Some((id, bare));
  }
  // ` (+<N> lines | <N> chars)]`
  let suffix = rest[digits..].strip_prefix(' ')?;
  let suffix_len = if let Some(tail) = suffix.strip_prefix('+') {
    let n = tail.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 || !tail[n..].starts_with(" lines]") {
      return None;
    }
    2 + n + " lines]".len()
  } else {
    let n = suffix.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 || !suffix[n..].starts_with(" chars]") {
      return None;
    }
    1 + n + " chars]".len()
  };
  Some((id, "[paste #".len() + digits + suffix_len))
}

/// Segment text merging valid paste markers and image markers into atomic units.
pub(crate) fn segment_with_markers(
  text: &str,
  valid_paste_ids: &dyn Fn(usize) -> bool,
) -> Vec<Segment> {
  let has_paste = text.contains("[paste #");
  let has_image = text.contains("[image #");
  let base = graphemes(text);
  if !has_paste && !has_image {
    return base;
  }

  let mut markers: Vec<MarkerSpan> = Vec::new();
  let bytes = text.as_bytes();
  let mut i = 0;
  while i < text.len() {
    if bytes[i] == b'[' {
      let rest = &text[i..];
      if let Some((id, len)) = parse_paste_marker(rest) {
        if valid_paste_ids(id) {
          markers.push(marker_span(text, i, len));
        }
        i += len;
        continue;
      }
      if let Some(len) = parse_image_marker(rest) {
        markers.push(marker_span(text, i, len));
        i += len;
        continue;
      }
    }
    i += 1;
  }
  if markers.is_empty() {
    return base;
  }

  let mut result: Vec<Segment> = Vec::new();
  let mut marker_idx = 0usize;
  for seg in base {
    while marker_idx < markers.len() && markers[marker_idx].char.1 <= seg.index {
      marker_idx += 1;
    }
    let in_marker = marker_idx < markers.len()
      && seg.index >= markers[marker_idx].char.0
      && seg.index < markers[marker_idx].char.1;
    if in_marker {
      if seg.index == markers[marker_idx].char.0 {
        let (start, end) = markers[marker_idx].byte;
        result.push(Segment {
          segment: text[start..end].to_string(),
          index: markers[marker_idx].char.0,
        });
      }
    } else {
      result.push(seg);
    }
  }
  result
}

/// `[image #N]` (the TS `IMAGE_MARKER_REGEX` grammar): the byte length of
/// the marker, or `None` when the head is malformed.
fn parse_image_marker(s: &str) -> Option<usize> {
  let rest = s.strip_prefix("[image #")?;
  let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
  if digits == 0 || !rest[digits..].starts_with(']') {
    return None;
  }
  Some("[image #".len() + digits + 1)
}

/// Byte and char-scalar bounds of one atomic marker within the source text.
struct MarkerSpan {
  byte: (usize, usize),
  char: (usize, usize),
}

/// One accepted marker's span at byte `start`: byte offsets slice the
/// marker text, char-scalar offsets index it in the same space as the
/// grapheme `Segment.index` values it is matched against (TS:
/// Intl.Segmenter + matchAll both index by code unit).
fn marker_span(text: &str, start: usize, len: usize) -> MarkerSpan {
  let end = start + len;
  MarkerSpan {
    byte: (start, end),
    char: (char_offset(text, start), char_offset(text, end)),
  }
}

/// Char-scalar offset of a byte offset into `text` (byte must be a char
/// boundary; markers and segment bounds always are).
fn char_offset(text: &str, byte: usize) -> usize {
  text.char_indices().take_while(|(b, _)| *b < byte).count()
}

/// Split a line into word-wrapped chunks (port of wordWrapLine).
pub fn word_wrap_line(
  line: &str,
  max_width: usize,
  segments: Option<Vec<Segment>>,
) -> Vec<TextChunk> {
  if line.is_empty() || max_width == 0 {
    return vec![TextChunk {
      text: String::new(),
      start_index: 0,
      end_index: 0,
    }];
  }
  if str_width(line) <= max_width {
    return vec![TextChunk {
      text: line.to_string(),
      start_index: 0,
      end_index: line.chars().count(),
    }];
  }
  let segments = segments.unwrap_or_else(|| graphemes(line));
  let mut seg_bytes = Vec::with_capacity(segments.len() + 1);
  let mut byte = 0usize;
  for seg in &segments {
    seg_bytes.push(byte);
    byte += seg.segment.len();
  }
  seg_bytes.push(byte);
  let mut chunks: Vec<TextChunk> = Vec::new();
  let mut current_width = 0usize;
  let mut chunk_start = 0usize;
  let mut chunk_start_byte = 0usize;
  let mut wrap_opp_index: isize = -1;
  let mut wrap_opp_width = 0usize;
  let mut wrap_opp_byte = 0usize;

  for i in 0..segments.len() {
    let seg = &segments[i];
    let grapheme = &seg.segment;
    let g_width = str_width(grapheme);
    let char_index = seg.index;
    let byte_index = seg_bytes[i];
    let is_ws = grapheme.chars().all(is_whitespace_char) && !grapheme.is_empty();

    if current_width + g_width > max_width {
      if wrap_opp_index >= 0 && current_width - wrap_opp_width + g_width <= max_width {
        let opp = wrap_opp_index as usize;
        chunks.push(TextChunk {
          text: line[chunk_start_byte..wrap_opp_byte].to_string(),
          start_index: chunk_start,
          end_index: opp,
        });
        chunk_start = opp;
        chunk_start_byte = wrap_opp_byte;
        current_width -= wrap_opp_width;
      } else if chunk_start < char_index {
        chunks.push(TextChunk {
          text: line[chunk_start_byte..byte_index].to_string(),
          start_index: chunk_start,
          end_index: char_index,
        });
        chunk_start = char_index;
        chunk_start_byte = byte_index;
        current_width = 0;
      }
      wrap_opp_index = -1;
    }

    if g_width > max_width {
      let sub_chunks = if graphemes(grapheme).len() == 1 {
        vec![TextChunk {
          text: grapheme.clone(),
          start_index: 0,
          end_index: grapheme.chars().count(),
        }]
      } else {
        word_wrap_line(grapheme, max_width, None)
      };
      let mut sub_byte = byte_index;
      for sc in &sub_chunks[..sub_chunks.len() - 1] {
        chunks.push(TextChunk {
          text: sc.text.clone(),
          start_index: char_index + sc.start_index,
          end_index: char_index + sc.end_index,
        });
        sub_byte += sc.text.len();
      }
      let last = &sub_chunks[sub_chunks.len() - 1];
      chunk_start = char_index + last.start_index;
      chunk_start_byte = sub_byte;
      current_width = str_width(&last.text);
      wrap_opp_index = -1;
      continue;
    }

    current_width += g_width;

    let next = segments.get(i + 1);
    let next_starts_word = next.is_some_and(|n| n.segment.chars().any(|c| !is_whitespace_char(c)));
    if is_ws && next_starts_word {
      if let Some(next) = next {
        wrap_opp_index = next.index as isize;
        wrap_opp_width = current_width;
        wrap_opp_byte = seg_bytes[i + 1];
      }
    }
  }

  chunks.push(TextChunk {
    text: line[chunk_start_byte..].to_string(),
    start_index: chunk_start,
    end_index: line.chars().count(),
  });
  chunks
}

#[cfg(test)]
#[path = "wrap_tests.rs"]
mod tests;
