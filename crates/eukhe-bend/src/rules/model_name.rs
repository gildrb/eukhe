use crate::wire::Writer;
use crate::Entry;

/// One rule over a name. Each rule is stated in plain words; a rule set
/// holds for a name when one of its rules does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameRule {
  /// The name holds one of these as a part.
  Contains(Vec<String>),
  /// The name is one of these.
  Is(Vec<String>),
  /// The name begins with one of these.
  Starts(Vec<String>),
  /// The name holds the first, and after it, on the same line (no line
  /// feed between), the second.
  Then(String, String),
  /// The name begins with one of `after`, then a run of ASCII digits
  /// that, after its leading zeros, has two or more digits or one digit
  /// not below `at_least` (for `at_least` 1-9: a number at least
  /// `at_least`); with `whole`, the run ends the name or a `-` follows it.
  Number {
    after: Vec<String>,
    at_least: u8,
    whole: bool,
  },
  /// The part of the name after its last `/` (the whole name when it has
  /// none) begins with one of these.
  SegmentStarts(Vec<String>),
}

/// Per group of names (in order), per rule set (in order): whether one
/// rule of the set holds for one name of the group.
#[must_use]
pub fn holds(sets: &[&[NameRule]], groups: &[&[String]]) -> Vec<bool> {
  let mut request = Writer::new();
  request.tag(0).count(sets.len());
  for set in sets {
    request.count(set.len());
    for rule in *set {
      put_rule(&mut request, rule);
    }
  }
  request.list(groups, |w, group| {
    put_strs(w, group);
  });
  Entry::ModelName.evaluate(&mut request, |reader| reader.list(crate::wire::read_bool))
}

fn put_rule(request: &mut Writer, rule: &NameRule) {
  match rule {
    NameRule::Contains(parts) => {
      request.tag(0);
      put_strs(request, parts);
    }
    NameRule::Is(names) => {
      request.tag(1);
      put_strs(request, names);
    }
    NameRule::Starts(heads) => {
      request.tag(2);
      put_strs(request, heads);
    }
    NameRule::Then(first, second) => {
      request.tag(3).prefix(first).prefix(second);
    }
    NameRule::Number {
      after,
      at_least,
      whole,
    } => {
      request.tag(4);
      put_strs(request, after);
      request.nat(u64::from(*at_least)).bool(*whole);
    }
    NameRule::SegmentStarts(heads) => {
      request.tag(5);
      put_strs(request, heads);
    }
  }
}

fn put_strs(request: &mut Writer, texts: &[String]) {
  request.list(texts, |w, text| {
    w.prefix(text);
  });
}

/// Each text with every maximal run of separators (a Unicode `White_Space`
/// char, `_`, `.` or `:`) replaced by one `-`.
#[must_use]
pub fn dash(texts: &[&str]) -> Vec<String> {
  let mut request = Writer::new();
  request.tag(1).count(texts.len());
  for text in texts {
    request.prefix(text);
  }
  Entry::ModelName.evaluate(&mut request, |reader| reader.list(crate::wire::read_string))
}

#[cfg(test)]
#[path = "model_name_tests.rs"]
mod tests;
