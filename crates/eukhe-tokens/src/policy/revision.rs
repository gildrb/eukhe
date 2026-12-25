pub(crate) type Revision = [u8; 3];

fn parse_component(value: &str) -> Option<u8> {
  if value.starts_with('+') {
    return None;
  }
  value.parse().ok()
}

pub(crate) fn parse_revision(value: &str) -> Option<Revision> {
  let mut out = [0; 3];
  for (index, part) in value.split(['.', '-']).enumerate() {
    *out.get_mut(index)? = parse_component(part)?;
  }
  Some(out)
}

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

#[derive(Clone, Copy, Debug)]
pub(crate) enum RevisionTerm {
  AtLeast(Revision),
  Below(Revision),
  AtMost(Revision),
  Equal(Revision),
}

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
