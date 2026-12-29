use eukhe_bend::rules::privacy::{
  ip_ends, Candidate, Class, BEFORE_BYTES, OTHER_MARK, REST_CHARS, WORD_MARK,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Found {
  pub(super) class: Class,
  pub(super) keep: usize,
  pub(super) end: usize,
}

impl Found {
  fn whole(class: Class, end: usize) -> Found {
    Found {
      class,
      keep: 0,
      end,
    }
  }
}

pub(super) fn is_word(c: char) -> bool {
  c.is_alphanumeric() || c == '_'
}

fn word_at(text: &str, at: usize) -> bool {
  text
    .get(at..)
    .and_then(|rest| rest.chars().next())
    .is_some_and(is_word)
}

pub(super) struct Ips {
  found: Vec<(usize, usize)>,
}

impl Ips {
  pub(super) fn of(text: &str) -> Ips {
    let mut starts = Vec::new();
    let mut candidates = Vec::new();
    let mut after_word = false;
    for (at, c) in text.char_indices() {
      if !after_word && could_start_ip(text.as_bytes(), at) {
        starts.push(at);
        candidates.push(candidate(text, at));
      }
      after_word = is_word(c);
    }
    let found = starts
      .into_iter()
      .zip(ip_ends(&candidates))
      .filter_map(|(at, chars)| chars.map(|chars| (at, at + chars_to_bytes(&text[at..], chars))))
      .collect();
    Ips { found }
  }

  pub(super) fn at(&self, at: usize) -> Option<usize> {
    self
      .found
      .binary_search_by_key(&at, |&(start, _)| start)
      .ok()
      .map(|index| self.found[index].1)
  }
}

fn could_start_ip(bytes: &[u8], at: usize) -> bool {
  let at_most = |from: usize, to: usize, want: u8| {
    bytes
      .get(at + from..bytes.len().min(at + to + 1))
      .is_some_and(|run| run.contains(&want))
  };
  let Some(&first) = bytes.get(at) else {
    return false;
  };
  if first == b':' {
    return bytes.get(at + 1) == Some(&b':');
  }
  if first.is_ascii_digit() {
    return at_most(1, 4, b':') || at_most(1, 3, b'.');
  }
  if first.is_ascii_hexdigit() {
    return at_most(1, 4, b':');
  }
  false
}

pub(super) fn candidate(text: &str, at: usize) -> Candidate {
  let mut start = at.saturating_sub(BEFORE_BYTES);
  while !text.is_char_boundary(start) {
    start += 1;
  }
  Candidate {
    before: text[start..at].chars().map(wire_char).collect(),
    rest: text[at..].chars().take(REST_CHARS).map(wire_char).collect(),
  }
}

fn wire_char(c: char) -> char {
  if c.is_ascii() {
    c
  } else if is_word(c) {
    WORD_MARK
  } else {
    OTHER_MARK
  }
}

pub(super) fn chars_to_bytes(text: &str, chars: usize) -> usize {
  text
    .char_indices()
    .nth(chars)
    .map_or(text.len(), |(index, _)| index)
}

fn byte(text: &str, at: usize) -> Option<u8> {
  text.as_bytes().get(at).copied()
}

fn byte_before(text: &str, at: usize) -> Option<u8> {
  at.checked_sub(1).and_then(|before| byte(text, before))
}

fn run_to(text: &str, at: usize, stop: usize, keep: impl Fn(u8) -> bool) -> usize {
  let run = text.as_bytes().get(at..stop).unwrap_or_default();
  at + run.iter().take_while(|b| keep(**b)).count()
}

fn run(text: &str, at: usize, keep: impl Fn(u8) -> bool) -> usize {
  run_to(text, at, text.len(), keep)
}

fn run_at_most(text: &str, at: usize, limit: usize, keep: impl Fn(u8) -> bool) -> usize {
  run_to(text, at, text.len().min(at + limit), keep)
}

type Detector<'a> = &'a dyn Fn(&str, usize) -> Option<Found>;

pub(super) fn detect(
  text: &str,
  at: usize,
  terms: &[Vec<char>],
  ips: &Ips,
  mapped: &[Class],
) -> Option<Found> {
  if let Some((class, end)) = token_at(text, at, mapped) {
    return Some(Found::whole(class, end));
  }
  let detectors: [Detector<'_>; 10] = [
    &private_key,
    &|t, a| term(t, a, terms),
    &vendor_key,
    &bearer,
    &email,
    &iban,
    &card,
    &ssn,
    &phone,
    &|_, a| ips.at(a).map(|end| Found::whole(Class::Ip, end)),
  ];
  detectors.iter().find_map(|detector| detector(text, at))
}

pub(super) fn token_at(text: &str, at: usize, mapped: &[Class]) -> Option<(Class, usize)> {
  let name_end = run(text, at, |b| b.is_ascii_uppercase());
  let name = text.get(at..name_end)?;
  let class = *mapped.iter().find(|class| class.name() == name)?;
  if byte(text, name_end) != Some(b'_') {
    return None;
  }
  let end = run(text, name_end + 1, |b| b.is_ascii_digit());
  (end > name_end + 1 && !word_at(text, end)).then_some((class, end))
}

fn private_key(text: &str, at: usize) -> Option<Found> {
  const BEGIN: &str = "-----BEGIN ";
  let rest = text.get(at..).and_then(|rest| rest.strip_prefix(BEGIN))?;
  let label_len = rest.find("-----")?;
  let label = &rest[..label_len];
  if !(label.contains("PRIVATE KEY") && label.bytes().all(|b| upper_digit(b) || b == b' ')) {
    return None;
  }
  let close = format!("-----END {label}-----");
  let body = at + BEGIN.len() + label_len + "-----".len();
  let end = body + text[body..].find(&close)? + close.len();
  Some(Found::whole(Class::Key, end))
}

/// What a vendor token's body must hold besides its charset.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mix {
  Any,
  Digit,
  DigitAndLetter,
  DigitUpperAndLower,
}

struct VendorKey {
  prefix: &'static str,
  body: fn(u8) -> bool,
  min: usize,
  max: usize,
  mix: Mix,
}

fn alnum(b: u8) -> bool {
  b.is_ascii_alphanumeric()
}

fn alnum_dash_underscore(b: u8) -> bool {
  b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn alnum_underscore(b: u8) -> bool {
  b.is_ascii_alphanumeric() || b == b'_'
}

fn alnum_dash(b: u8) -> bool {
  b.is_ascii_alphanumeric() || b == b'-'
}

fn upper_digit(b: u8) -> bool {
  b.is_ascii_uppercase() || b.is_ascii_digit()
}

fn lower_hex(b: u8) -> bool {
  b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

const VENDOR_KEYS: &[VendorKey] = &[
  VendorKey {
    prefix: "sk-",
    body: alnum_dash_underscore,
    min: 32,
    max: 512,
    mix: Mix::DigitUpperAndLower,
  },
  VendorKey {
    prefix: "ghp_",
    body: alnum,
    min: 36,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "gho_",
    body: alnum,
    min: 36,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "ghu_",
    body: alnum,
    min: 36,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "ghs_",
    body: alnum,
    min: 36,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "ghr_",
    body: alnum,
    min: 36,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "github_pat_",
    body: alnum_underscore,
    min: 22,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "xoxa-",
    body: alnum_dash,
    min: 10,
    max: 255,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "xoxb-",
    body: alnum_dash,
    min: 10,
    max: 255,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "xoxp-",
    body: alnum_dash,
    min: 10,
    max: 255,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "xoxr-",
    body: alnum_dash,
    min: 10,
    max: 255,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "xoxs-",
    body: alnum_dash,
    min: 10,
    max: 255,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "AKIA",
    body: upper_digit,
    min: 16,
    max: 16,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "ASIA",
    body: upper_digit,
    min: 16,
    max: 16,
    mix: Mix::Digit,
  },
  VendorKey {
    prefix: "AIza",
    body: alnum_dash_underscore,
    min: 35,
    max: 35,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "glpat-",
    body: alnum_dash_underscore,
    min: 20,
    max: 255,
    mix: Mix::DigitAndLetter,
  },
  VendorKey {
    prefix: "dop_v1_",
    body: lower_hex,
    min: 64,
    max: 64,
    mix: Mix::Any,
  },
  VendorKey {
    prefix: "shpat_",
    body: lower_hex,
    min: 32,
    max: 32,
    mix: Mix::Any,
  },
  VendorKey {
    prefix: "shpss_",
    body: lower_hex,
    min: 32,
    max: 32,
    mix: Mix::Any,
  },
  VendorKey {
    prefix: "shpca_",
    body: lower_hex,
    min: 32,
    max: 32,
    mix: Mix::Any,
  },
  VendorKey {
    prefix: "npm_",
    body: alnum,
    min: 36,
    max: 36,
    mix: Mix::DigitAndLetter,
  },
];

fn mixed(body: &[u8], mix: Mix) -> bool {
  let digit = body.iter().any(u8::is_ascii_digit);
  let upper = body.iter().any(u8::is_ascii_uppercase);
  let lower = body.iter().any(u8::is_ascii_lowercase);
  if mix == Mix::Any {
    return true;
  }
  if mix == Mix::Digit {
    return digit;
  }
  if mix == Mix::DigitAndLetter {
    return digit && (upper || lower);
  }
  digit && upper && lower
}

fn vendor_key(text: &str, at: usize) -> Option<Found> {
  let rest = text.get(at..)?;
  VENDOR_KEYS.iter().find_map(|key| {
    rest.strip_prefix(key.prefix)?;
    let body = at + key.prefix.len();
    let end = run_at_most(text, body, key.max + 1, key.body);
    let len = end - body;
    ((key.min..=key.max).contains(&len)
      && mixed(&text.as_bytes()[body..end], key.mix)
      && !word_at(text, end))
    .then_some(Found::whole(Class::Key, end))
  })
}

fn bearer(text: &str, at: usize) -> Option<Found> {
  let rest = text.get(at..)?;
  rest
    .strip_prefix("Bearer ")
    .or_else(|| rest.strip_prefix("bearer "))?;
  let body = at + "Bearer ".len();
  let token_end = run_at_most(text, body, 4097, |b| {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'-')
  });
  let end = run(text, token_end, |b| b == b'=');
  let token = &text.as_bytes()[body..token_end];
  ((20..=4096).contains(&token.len()) && mixed(token, Mix::DigitAndLetter) && !word_at(text, end))
    .then_some(Found {
      class: Class::Key,
      keep: "Bearer ".len(),
      end,
    })
}

const IBAN_LENGTHS: &[(&str, usize)] = &[
  ("AD", 24),
  ("AE", 23),
  ("AL", 28),
  ("AT", 20),
  ("AZ", 28),
  ("BA", 20),
  ("BE", 16),
  ("BG", 22),
  ("BH", 22),
  ("BI", 27),
  ("BR", 29),
  ("BY", 28),
  ("CH", 21),
  ("CR", 22),
  ("CY", 28),
  ("CZ", 24),
  ("DE", 22),
  ("DJ", 27),
  ("DK", 18),
  ("DO", 28),
  ("EE", 20),
  ("EG", 29),
  ("ES", 24),
  ("FI", 18),
  ("FK", 18),
  ("FO", 18),
  ("FR", 27),
  ("GB", 22),
  ("GE", 22),
  ("GI", 23),
  ("GL", 18),
  ("GR", 27),
  ("GT", 28),
  ("HR", 21),
  ("HU", 28),
  ("IE", 22),
  ("IL", 23),
  ("IQ", 23),
  ("IS", 26),
  ("IT", 27),
  ("JO", 30),
  ("KW", 30),
  ("KZ", 20),
  ("LB", 28),
  ("LC", 32),
  ("LI", 21),
  ("LT", 20),
  ("LU", 20),
  ("LV", 21),
  ("LY", 25),
  ("MC", 27),
  ("MD", 24),
  ("ME", 22),
  ("MK", 19),
  ("MN", 20),
  ("MR", 27),
  ("MT", 31),
  ("MU", 30),
  ("NI", 28),
  ("NL", 18),
  ("NO", 15),
  ("OM", 23),
  ("PK", 24),
  ("PL", 28),
  ("PS", 29),
  ("PT", 25),
  ("QA", 29),
  ("RO", 24),
  ("RS", 22),
  ("RU", 33),
  ("SA", 24),
  ("SC", 31),
  ("SD", 18),
  ("SE", 24),
  ("SI", 19),
  ("SK", 24),
  ("SM", 27),
  ("SO", 23),
  ("ST", 25),
  ("SV", 28),
  ("TL", 23),
  ("TN", 24),
  ("TR", 26),
  ("UA", 29),
  ("VA", 22),
  ("VG", 24),
  ("XK", 20),
  ("YE", 30),
];

fn iban(text: &str, at: usize) -> Option<Found> {
  let bytes = text.as_bytes();
  let head = bytes.get(at..at + 4)?;
  let (letters, digits) = head.split_at(2);
  if !(letters.iter().all(u8::is_ascii_uppercase) && digits.iter().all(u8::is_ascii_digit)) {
    return None;
  }
  let country = &text[at..at + 2];
  let (_, length) = IBAN_LENGTHS.iter().find(|(code, _)| *code == country)?;
  let mut chars: Vec<u8> = head.to_vec();
  let mut end = at + 4;
  if byte(text, end) == Some(b' ') {
    while chars.len() < *length && byte(text, end) == Some(b' ') {
      let group = end + 1;
      let group_end = run(text, group, upper_digit).min(group + 4);
      let size = group_end - group;
      if size < 4 && chars.len() + size != *length {
        return None;
      }
      chars.extend_from_slice(&bytes[group..group_end]);
      end = group_end;
    }
  } else {
    end = run(text, end, upper_digit);
    chars.extend_from_slice(&bytes[at + 4..end]);
  }
  (chars.len() == *length && !word_at(text, end) && iban_sum(&chars) == 1)
    .then_some(Found::whole(Class::Iban, end))
}

fn iban_sum(chars: &[u8]) -> u32 {
  chars[4..].iter().chain(&chars[..4]).fold(0u32, |sum, &c| {
    if c.is_ascii_digit() {
      (sum * 10 + u32::from(c - b'0')) % 97
    } else {
      (sum * 100 + u32::from(c - b'A') + 10) % 97
    }
  })
}

const TEST_CARDS: &[&str] = &[
  "4242424242424242",
  "4111111111111111",
  "4012888888881881",
  "4000056655665556",
  "4000000000000002",
  "5555555555554444",
  "5105105105105100",
  "2223003122003222",
  "5200828282828210",
  "378282246310005",
  "371449635398431",
  "6011111111111117",
  "6011000990139424",
  "3566002020360505",
  "30569309025904",
  "38520000023237",
];

fn card(text: &str, at: usize) -> Option<Found> {
  if byte_before(text, at) == Some(b'.') {
    return None;
  }
  let first = run(text, at, |b| b.is_ascii_digit()) - at;
  if !matches!(first, 4 | 13..=19) {
    return None;
  }
  let mut groups = [(0usize, 0usize); 5];
  let mut count = 0;
  let mut separator = None;
  let mut start = at;
  loop {
    let end = run(text, start, |b| b.is_ascii_digit());
    groups[count] = (start, end);
    count += 1;
    let Some(next) = byte(text, end).filter(|b| matches!(b, b' ' | b'-')) else {
      break;
    };
    if separator.is_some_and(|kind| kind != next)
      || !byte(text, end + 1).is_some_and(|b| b.is_ascii_digit())
      || count == groups.len()
    {
      break;
    }
    separator = Some(next);
    start = end + 1;
  }
  let bytes = text.as_bytes();
  (1..=count).rev().find_map(|taken| {
    let mut sizes = [0usize; 5];
    let mut digits = [0u8; 19];
    let mut len = 0;
    for (index, (start, end)) in groups[..taken].iter().enumerate() {
      sizes[index] = end - start;
      if len + sizes[index] > digits.len() {
        return None;
      }
      digits[len..len + sizes[index]].copy_from_slice(&bytes[*start..*end]);
      len += sizes[index];
    }
    let digits = &digits[..len];
    let end = groups[taken - 1].1;
    let sizes_slice = &sizes[..taken];
    let last = sizes_slice[taken - 1];
    let shaped = if taken == 1 {
      (13..=19).contains(&sizes_slice[0])
    } else if matches!(sizes_slice, [4, 6, 4 | 5]) {
      true
    } else {
      sizes_slice[..taken - 1].iter().all(|size| *size == 4) && (1..=4).contains(&last)
    };
    let after_ok = !number_goes_on(text, end);
    (shaped
      && after_ok
      && network(digits)
      && luhn(digits)
      && !TEST_CARDS.iter().any(|test| test.as_bytes() == digits))
    .then_some(Found::whole(Class::Card, end))
  })
}

struct CardNetwork {
  prefixes: &'static [(usize, u32, u32)],
  lengths: &'static [usize],
}

const CARD_NETWORKS: &[CardNetwork] = &[
  CardNetwork {
    prefixes: &[(1, 4, 4)],
    lengths: &[13, 16, 19],
  },
  CardNetwork {
    prefixes: &[(2, 51, 55), (4, 2221, 2720)],
    lengths: &[16],
  },
  CardNetwork {
    prefixes: &[(2, 34, 34), (2, 37, 37)],
    lengths: &[15],
  },
  CardNetwork {
    prefixes: &[(4, 6011, 6011), (3, 644, 649), (2, 65, 65)],
    lengths: &[16, 17, 18, 19],
  },
  CardNetwork {
    prefixes: &[(3, 300, 305), (2, 36, 36), (2, 38, 38), (2, 39, 39)],
    lengths: &[14, 15, 16, 17, 18, 19],
  },
  CardNetwork {
    prefixes: &[(4, 3528, 3589)],
    lengths: &[16, 17, 18, 19],
  },
  CardNetwork {
    prefixes: &[(2, 62, 62)],
    lengths: &[16, 17, 18, 19],
  },
];

fn network(digits: &[u8]) -> bool {
  let prefix = |count: usize| {
    digits
      .iter()
      .take(count)
      .fold(0u32, |value, digit| value * 10 + u32::from(digit - b'0'))
  };
  let prefixes = [prefix(1), prefix(2), prefix(3), prefix(4)];
  CARD_NETWORKS.iter().any(|rule| {
    rule
      .prefixes
      .iter()
      .any(|&(count, low, high)| (low..=high).contains(&prefixes[count - 1]))
      && rule.lengths.contains(&digits.len())
  })
}

fn luhn(digits: &[u8]) -> bool {
  let sum: u32 = digits
    .iter()
    .rev()
    .enumerate()
    .map(|(index, &b)| {
      let digit = u32::from(b - b'0');
      if index % 2 == 1 {
        let doubled = digit * 2;
        doubled / 10 + doubled % 10
      } else {
        digit
      }
    })
    .sum();
  sum.is_multiple_of(10)
}

fn term(text: &str, at: usize, terms: &[Vec<char>]) -> Option<Found> {
  let rest = text.get(at..)?;
  terms.iter().find_map(|term| {
    let mut chars = rest.char_indices();
    let mut end = at;
    for &wanted in term {
      let (index, seen) = chars.next()?;
      if !(seen == wanted || seen.to_lowercase().eq(wanted.to_lowercase())) {
        return None;
      }
      end = at + index + seen.len_utf8();
    }
    (!word_at(text, end)).then_some(Found::whole(Class::Person, end))
  })
}

fn local_char(b: u8) -> bool {
  b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn email(text: &str, at: usize) -> Option<Found> {
  let bytes = text.as_bytes();
  if !byte(text, at)?.is_ascii_alphanumeric() || byte_before(text, at).is_some_and(local_char) {
    return None;
  }
  let at_sign = run(text, at, local_char);
  let local = &bytes[at..at_sign];
  if byte(text, at_sign) != Some(b'@')
    || local.len() > 64
    || local.ends_with(b".")
    || local.windows(2).any(|pair| pair == b"..")
  {
    return None;
  }
  let mut labels: Vec<(usize, usize)> = Vec::new();
  let mut start = at_sign + 1;
  loop {
    let end = run(text, start, alnum_dash);
    if !(1..=63).contains(&(end - start)) || bytes[start] == b'-' || bytes[end - 1] == b'-' {
      return None;
    }
    labels.push((start, end));
    if byte(text, end) == Some(b'.')
      && byte(text, end + 1).is_some_and(|b| b.is_ascii_alphanumeric())
    {
      start = end + 1;
    } else {
      break;
    }
  }
  let (first_start, first_end) = labels[0];
  let (last_start, end) = labels[labels.len() - 1];
  let tld = &bytes[last_start..end];
  let first = &bytes[first_start..first_end];
  let resolution = first
    .strip_suffix(b"x")
    .is_some_and(|head| !head.is_empty() && head.iter().all(u8::is_ascii_digit));
  let scp_remote =
    byte(text, end) == Some(b':') && byte(text, end + 1).is_some_and(|b| !b.is_ascii_whitespace());
  (labels.len() >= 2
    && (2..=24).contains(&tld.len())
    && tld.iter().all(u8::is_ascii_alphabetic)
    && !resolution
    && !scp_remote
    && !word_at(text, end)
    && !matches!(byte(text, end), Some(b'-' | b'@')))
  .then_some(Found::whole(Class::Email, end))
}

fn digits_at(text: &str, at: usize, count: usize) -> bool {
  text
    .as_bytes()
    .get(at..at + count)
    .is_some_and(|run| run.iter().all(u8::is_ascii_digit))
}

fn number_continues(text: &str, end: usize, separator: u8) -> bool {
  word_at(text, end)
    || (byte(text, end) == Some(separator)
      && byte(text, end + 1).is_some_and(|b| b.is_ascii_digit()))
}

fn continues(text: &str, end: usize) -> bool {
  number_continues(text, end, b'-')
}

fn number_goes_on(text: &str, end: usize) -> bool {
  number_continues(text, end, b'.')
}

fn dashed_number(
  text: &str,
  at: usize,
  mid: usize,
  last: usize,
) -> Option<(&str, &str, &str, usize)> {
  let mid_at = at + 4;
  let last_at = mid_at + mid + 1;
  let end = last_at + last;
  let shaped = digits_at(text, at, 3)
    && byte(text, at + 3) == Some(b'-')
    && digits_at(text, mid_at, mid)
    && byte(text, last_at - 1) == Some(b'-')
    && digits_at(text, last_at, last);
  if !shaped || byte_before(text, at) == Some(b'-') || continues(text, end) {
    return None;
  }
  Some((
    &text[at..at + 3],
    &text[mid_at..last_at - 1],
    &text[last_at..end],
    end,
  ))
}

fn ssn(text: &str, at: usize) -> Option<Found> {
  let (area, group, serial, end) = dashed_number(text, at, 2, 4)?;
  (area != "000" && area != "666" && !area.starts_with('9') && group != "00" && serial != "0000")
    .then_some(Found::whole(Class::Id, end))
}

fn phone(text: &str, at: usize) -> Option<Found> {
  let byte = byte(text, at)?;
  if byte == b'+' {
    international_phone(text, at)
  } else if matches!(byte, b'2'..=b'9') {
    north_american_phone(text, at)
  } else {
    None
  }
}

fn international_phone(text: &str, at: usize) -> Option<Found> {
  if matches!(byte_before(text, at), Some(b')' | b']' | b'.')) {
    return None;
  }
  let bytes = text.as_bytes();
  let mut index = at + 1;
  let mut end = at + 1;
  let mut digits = 0;
  while let Some(b) = byte(text, index) {
    if b.is_ascii_digit() {
      digits += 1;
      end = index + 1;
    } else if matches!(b, b' ' | b'-' | b'(' | b')') && index > at + 1 {
      // One separator at a time, and only between digits and
      // parentheses.
      let next = bytes.get(index + 1).copied();
      if !next.is_some_and(|n| n.is_ascii_digit() || n == b'(' || (b == b')' && n == b' ')) {
        break;
      }
    } else {
      break;
    }
    index += 1;
    if index - at > 24 {
      return None;
    }
  }
  ((8..=15).contains(&digits)
    && byte(text, at + 1).is_some_and(|b| b.is_ascii_digit())
    && !number_goes_on(text, end))
  .then_some(Found::whole(Class::Phone, end))
}

fn north_american_phone(text: &str, at: usize) -> Option<Found> {
  let (_, exchange, _, end) = dashed_number(text, at, 3, 4)?;
  let first = exchange.as_bytes()[0];
  ((b'2'..=b'9').contains(&first)).then_some(Found::whole(Class::Phone, end))
}
