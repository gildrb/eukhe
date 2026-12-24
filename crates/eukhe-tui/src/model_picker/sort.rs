pub(super) fn version_key(id: &str) -> Vec<String> {
  id.split(|character: char| !character.is_ascii_digit())
    .filter(|run| !run.is_empty())
    .map(str::to_string)
    .collect()
}

fn numeric_key(run: &str) -> (usize, &str) {
  let digits = run.trim_start_matches('0');
  (digits.len(), digits)
}

pub(super) fn version_desc(a: &[String], b: &[String]) -> std::cmp::Ordering {
  fn versions(parts: &[String]) -> impl Iterator<Item = (usize, &str)> {
    parts.iter().map(|part| numeric_key(part))
  }
  versions(b).cmp(versions(a))
}

pub(super) fn natural_cmp(mut a: &str, mut b: &str) -> std::cmp::Ordering {
  fn split_run(text: &str) -> (&str, &str, bool) {
    let digits = text.as_bytes()[0].is_ascii_digit();
    let end = text
      .find(|character: char| character.is_ascii_digit() != digits)
      .unwrap_or(text.len());
    let (run, rest) = text.split_at(end);
    (run, rest, digits)
  }

  while !a.is_empty() && !b.is_empty() {
    let (left, left_rest, left_digits) = split_run(a);
    let (right, right_rest, right_digits) = split_run(b);
    let order = if left_digits && right_digits {
      numeric_key(left).cmp(&numeric_key(right))
    } else {
      left.cmp(right)
    };
    if !order.is_eq() {
      return order;
    }
    a = left_rest;
    b = right_rest;
  }
  a.cmp(b)
}
