use super::{
  messages::{
    AbsoluteRangeOp, ABORT_MARKER, BEGIN_PATCH_MARKER, END_PATCH_MARKER, HL_FILE_HASH_LENGTH,
  },
  types::{Anchor, Cursor, FileOp, ParsedRange},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockTarget {
  Span {
    op: AbsoluteRangeOp,
    range: ParsedRange,
  },
  Block {
    op: AbsoluteRangeOp,
    anchor: Anchor,
  },
  Gap(Cursor),
  GapBlock(Anchor),
}

impl BlockTarget {
  pub(super) fn is_cut(self) -> bool {
    matches!(
      self,
      Self::Span {
        op: AbsoluteRangeOp::Cut,
        ..
      } | Self::Block {
        op: AbsoluteRangeOp::Cut,
        ..
      }
    )
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token {
  Blank {
    line_num: u32,
  },
  EnvelopeBegin {
    line_num: u32,
  },
  EnvelopeEnd {
    line_num: u32,
  },
  Abort {
    line_num: u32,
  },
  Header {
    line_num: u32,
    path: String,
    file_hash: Option<String>,
  },
  File {
    line_num: u32,
    op: FileOp,
  },
  OpBlock {
    line_num: u32,
    target: BlockTarget,
    register: Option<String>,
    had_colon: bool,
  },
  PayloadLiteral {
    line_num: u32,
    text: String,
  },
  Raw {
    line_num: u32,
    text: String,
  },
}

pub(crate) fn tokenize(text: &str) -> Vec<Token> {
  text
    .split_terminator('\n')
    .zip(1_u32..)
    .map(|(row, line_num)| classify_line(row.strip_suffix('\r').unwrap_or(row), line_num))
    .collect()
}

pub(crate) fn is_hunk_header_text(text: &str) -> bool {
  parse_hunk_header(text, 0).is_some()
}

fn number(raw: &str) -> Option<(Anchor, &str)> {
  if raw.starts_with('0') {
    return None;
  }
  let tail = raw.trim_start_matches(|c: char| c.is_ascii_digit());
  let line = raw[..raw.len() - tail.len()].parse().ok()?;
  Some((Anchor { line }, tail))
}

fn parse_span(raw: &str, op: AbsoluteRangeOp) -> Option<(BlockTarget, &str)> {
  let (start, tail) = number(raw)?;
  let tail =
    tail.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '.' | '=' | '…'));
  if let Some(rest) = tail.strip_prefix('*') {
    return Some((BlockTarget::Block { op, anchor: start }, rest));
  }
  let (end, rest) = number(tail).unwrap_or((start, tail));
  Some((
    BlockTarget::Span {
      op,
      range: ParsedRange { start, end },
    },
    rest,
  ))
}

fn parse_put(raw: &str) -> Option<(BlockTarget, &str)> {
  let Some(rest) = raw.strip_prefix(['<', '>']) else {
    return parse_span(raw, AbsoluteRangeOp::Replace);
  };
  let after = raw.starts_with('>');
  let rest = rest.trim_start();
  if after {
    if let Some(tail) = rest.strip_prefix('$') {
      return Some((BlockTarget::Gap(Cursor::Eof), tail));
    }
  }
  let (anchor, tail) = number(rest)?;
  if let Some(rest) = tail.strip_prefix('*') {
    return Some((BlockTarget::GapBlock(anchor), rest));
  }
  let cursor = if after {
    Cursor::AfterAnchor(anchor)
  } else if anchor.line == 1 {
    Cursor::Bof
  } else {
    Cursor::BeforeAnchor(anchor)
  };
  Some((BlockTarget::Gap(cursor), tail))
}

fn parse_suffix(raw: &str, target: BlockTarget, line_num: u32) -> Option<Token> {
  let mut rest = raw.trim_start();
  let register = if let Some(register_raw) = rest.strip_prefix('@') {
    let name_len = register_raw
      .bytes()
      .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
      .count();
    if name_len == 0 || name_len > 64 {
      return None;
    }
    rest = register_raw[name_len..].trim_start();
    Some(register_raw[..name_len].to_owned())
  } else {
    None
  };
  let had_colon = rest == ":";
  (rest.is_empty() || had_colon).then_some(Token::OpBlock {
    line_num,
    target,
    register,
    had_colon,
  })
}

fn keyword_tail<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
  let rest = line.strip_prefix(keyword)?;
  if rest.is_empty()
    || rest.starts_with(':')
    || rest.chars().next().is_some_and(char::is_whitespace)
  {
    Some(rest)
  } else {
    None
  }
}

fn parse_hunk_header(line: &str, line_num: u32) -> Option<Token> {
  let line = line.trim();
  if line == "REM" {
    return Some(Token::File {
      line_num,
      op: FileOp::Rem,
    });
  }
  if let Some(rest) = keyword_tail(line, "MV") {
    let dest = unquote_path(rest.trim())?.to_owned();
    return (!dest.is_empty()).then_some(Token::File {
      line_num,
      op: FileOp::Move { dest },
    });
  }
  let (target, tail) = if let Some(rest) = keyword_tail(line, "PUT") {
    parse_put(rest.trim_start())?
  } else {
    parse_span(
      keyword_tail(line, "CUT")?.trim_start(),
      AbsoluteRangeOp::Cut,
    )?
  };
  parse_suffix(tail, target, line_num)
}

pub(super) fn unquote_path(raw: &str) -> Option<&str> {
  let Some(quote @ (b'\'' | b'"')) = raw.bytes().next() else {
    return Some(raw);
  };
  raw[1..].strip_suffix(char::from(quote))
}

pub(crate) fn header_path_has_orphan_bracket(path: &str) -> bool {
  let mut depth = 0u32;
  for byte in path.bytes() {
    match byte {
      b'[' => depth += 1,
      b']' if depth == 0 => return true,
      b']' => depth -= 1,
      _ => {}
    }
  }
  false
}

pub(super) fn is_file_hash_tag(tag: &str) -> bool {
  tag.len() == HL_FILE_HASH_LENGTH && tag.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn parse_header(line: &str) -> Option<(&str, Option<String>)> {
  let body = line.strip_prefix("[")?.strip_suffix("]")?;
  let (path, hash) = if let Some((path, hash)) = body.rsplit_once('#') {
    if !is_file_hash_tag(hash) {
      return None;
    }
    (path, Some(hash.to_ascii_uppercase()))
  } else {
    (body, None)
  };
  (!path.is_empty() && !path.contains('#') && !header_path_has_orphan_bracket(path))
    .then_some((path, hash))
}

fn classify_line(line: &str, line_num: u32) -> Token {
  if line.is_empty() {
    return Token::Blank { line_num };
  }
  let trimmed = line.trim_end();
  match trimmed {
    BEGIN_PATCH_MARKER => return Token::EnvelopeBegin { line_num },
    END_PATCH_MARKER => return Token::EnvelopeEnd { line_num },
    ABORT_MARKER => return Token::Abort { line_num },
    _ => {}
  }
  if let Some((path, file_hash)) = parse_header(trimmed) {
    return Token::Header {
      line_num,
      path: path.to_owned(),
      file_hash,
    };
  }
  if let Some(token) = parse_hunk_header(trimmed, line_num) {
    return token;
  }
  if let Some(text) = line.strip_prefix('+') {
    return Token::PayloadLiteral {
      line_num,
      text: text.to_string(),
    };
  }
  Token::Raw {
    line_num,
    text: line.to_string(),
  }
}
