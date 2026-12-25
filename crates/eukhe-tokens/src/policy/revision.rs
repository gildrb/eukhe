/// A parsed `major.minor.patch` revision; the derived order is
/// lexicographic over the components.
pub(crate) type Revision = [u8; 3];

/// One decimal component: non-empty ASCII digits, at most 255.
fn parse_component(value: &str) -> Option<u8> {
  // Integer parsing accepts a leading `+`; revision components do not.
  if value.starts_with('+') {
    return None;
  }
  value.parse().ok()
}

/// An explicit revision literal: one to three components separated by `.`
/// or `-` (`"4.6"`, `"4-6-1"`); `None` when malformed.
pub(crate) fn parse_revision(value: &str) -> Option<Revision> {
  let mut out = [0; 3];
  // `split` yields at least one part, so a parsed revision always has one.
  for (index, part) in value.split(['.', '-']).enumerate() {
    *out.get_mut(index)? = parse_component(part)?;
  }
  Some(out)
}

/// A leading revision of an id tail that begins with a digit: up to three
/// components separated by `.`, or by `-` followed by a digit
/// (`"4-6-turbo"` → `[4, 6, 0]`). A component whose digits run straight into
/// a letter is a size token (`qwen3-32b`, `llama-3.3-70b`), never a revision
/// component.
pub(crate) fn parse_revision_prefix(value: &str) -> Option<Revision> {
  fn component(value: &str) -> Option<(u8, &str)> {
    let rest = value.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
      return None;
    }
    let digits = &value[..value.len() - rest.len()];
    Some((digits.parse().ok()?, rest))
  }

  let (major, mut rest) = component(value)?;
  let mut revision = [major, 0, 0];
  for slot in &mut revision[1..] {
    let Some((number, tail)) = rest.strip_prefix(['.', '-']).and_then(component) else {
      break;
    };
    *slot = number;
    rest = tail;
  }
  Some(revision)
}

/// One comparison of a cascade rule's `revision ">=2.5 <4"` conjunction.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RevisionTerm {
  AtLeast(Revision),
  Below(Revision),
  AtMost(Revision),
  Equal(Revision),
}

/// Whether `revision` satisfies every term of the conjunction.
pub(crate) fn revision_satisfies(revision: Revision, terms: &[RevisionTerm]) -> bool {
  terms.iter().all(|term| match *term {
    RevisionTerm::AtLeast(floor) => revision >= floor,
    RevisionTerm::Below(ceiling) => revision < ceiling,
    RevisionTerm::AtMost(ceiling) => revision <= ceiling,
    RevisionTerm::Equal(exact) => revision == exact,
  })
}

#[cfg(test)]
#[path = "revision_tests.rs"]
mod tests;
