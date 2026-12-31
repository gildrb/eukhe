use crate::render::text_shapes::TextShape;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum AutolinkShape {
  Angle = 120,
  Bare = 121,
  Backpedal = 122,
}

impl TextShape for AutolinkShape {
  fn id(self) -> u32 {
    self as u32
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AutolinkToken {
  pub raw: String,
  pub text: String,
  pub href: String,
}

fn before_space(src: &str) -> &str {
  src.find(char::is_whitespace).map_or(src, |end| &src[..end])
}

pub(crate) fn angle_token(src: &str) -> Option<AutolinkToken> {
  let caps = AutolinkShape::Angle.captures(before_space(src))?;
  let raw = caps.get(0)?.to_string();
  let text = caps.get(1)?.to_string();
  let href = if caps.get(2).is_some() {
    format!("mailto:{text}")
  } else {
    text.clone()
  };
  Some(AutolinkToken { raw, text, href })
}

pub(crate) fn bare_token(src: &str) -> Option<AutolinkToken> {
  let caps = AutolinkShape::Bare.captures(before_space(src))?;
  if caps.get(2).is_some() {
    let raw = caps.get(0)?.to_string();
    let href = format!("mailto:{raw}");
    return Some(AutolinkToken {
      text: raw.clone(),
      href,
      raw,
    });
  }
  let scheme = caps.get(1)?;
  let matched = caps.get(0)?;
  let mut start = 0;
  let mut end = matched.len();
  while let Some(m) = AutolinkShape::Backpedal.find(&matched[start..end]) {
    if m.start() == 0 && m.end() == end - start {
      break;
    }
    start += m.start();
    end = start + m.end() - m.start();
  }
  let text = &matched[start..end];
  let href = if scheme == "www." {
    format!("http://{text}")
  } else {
    text.to_string()
  };
  Some(AutolinkToken {
    raw: text.to_string(),
    text: text.to_string(),
    href,
  })
}

pub(crate) fn bare_candidate(bytes: &[u8], i: usize, line_has_at: bool) -> bool {
  let rest = &bytes[i..];
  let scheme = match bytes[i] {
    b'h' | b'H' => starts_with(rest, b"http://") || starts_with(rest, b"https://"),
    b'f' | b'F' => starts_with(rest, b"ftp://"),
    b'w' => rest.starts_with(b"www."),
    _ => false,
  };
  if scheme {
    return true;
  }
  if line_has_at && (i == 0 || !is_local_part(bytes[i - 1])) {
    let mut j = i;
    while j < bytes.len() && is_local_part(bytes[j]) {
      j += 1;
    }
    if bytes.get(j) == Some(&b'@') {
      return true;
    }
  }
  false
}

fn is_local_part(c: u8) -> bool {
  c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-')
}

fn starts_with(bytes: &[u8], prefix: &[u8]) -> bool {
  bytes
    .get(..prefix.len())
    .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}
