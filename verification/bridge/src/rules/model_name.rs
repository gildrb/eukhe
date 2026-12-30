use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameRule {
  Contains(Vec<String>),
  Is(Vec<String>),
  Starts(Vec<String>),
  Then(String, String),
  Number {
    after: Vec<String>,
    at_least: u8,
    whole: bool,
  },
  SegmentStarts(Vec<String>),
}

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
