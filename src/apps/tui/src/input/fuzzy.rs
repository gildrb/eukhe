fn lowercase_chars(value: &str) -> Vec<char> {
  if value.is_ascii() {
    value
      .bytes()
      .map(|byte| char::from(byte.to_ascii_lowercase()))
      .collect()
  } else {
    value.to_lowercase().chars().collect()
  }
}

#[must_use]
pub fn fuzzy_match(query: &str, text: &str) -> Option<f64> {
  let text_lower: Vec<char> = lowercase_chars(text);
  FuzzyQuery::new(lowercase_chars(query)).score(&text_lower)
}

#[derive(Debug)]
pub(crate) struct FuzzyQuery {
  lower: Vec<char>,
  swapped: Option<Vec<char>>,
}

impl FuzzyQuery {
  pub(crate) fn new(lower: Vec<char>) -> Self {
    let swapped = swapped_groups(&lower);
    FuzzyQuery { lower, swapped }
  }

  pub(crate) fn score(&self, text_lower: &[char]) -> Option<f64> {
    let primary = match_query(&self.lower, text_lower);
    if primary.is_some() {
      return primary;
    }
    let swapped = match_query(self.swapped.as_deref()?, text_lower)?;
    Some(swapped + 5.0)
  }

  pub(crate) fn chars(&self) -> &[char] {
    &self.lower
  }
}

fn swapped_groups(query_lower: &[char]) -> Option<Vec<char>> {
  let letters: String = query_lower
    .iter()
    .filter(|c| c.is_ascii_lowercase())
    .collect();
  let digits: String = query_lower.iter().filter(|c| c.is_ascii_digit()).collect();
  if letters.is_empty() || digits.is_empty() || letters.len() + digits.len() != query_lower.len() {
    return None;
  }
  if query_lower[0].is_ascii_lowercase() {
    Some(format!("{digits}{letters}").chars().collect())
  } else {
    Some(format!("{letters}{digits}").chars().collect())
  }
}

fn match_query(query_lower: &[char], text_lower: &[char]) -> Option<f64> {
  if query_lower.is_empty() {
    return Some(0.0);
  }
  if query_lower.len() > text_lower.len() {
    return None;
  }
  let mut query_index = 0usize;
  let mut score = 0.0f64;
  let mut last_match_index: Option<usize> = None;
  let mut consecutive_matches = 0i32;
  for i in 0..text_lower.len() {
    if query_index < query_lower.len() && text_lower[i] == query_lower[query_index] {
      let is_word_boundary =
        i == 0 || matches!(text_lower[i - 1], ' ' | '\t' | '-' | '_' | '.' | '/' | ':');
      if last_match_index == Some(i.saturating_sub(1)) {
        consecutive_matches += 1;
        score -= f64::from(consecutive_matches * 5);
      } else {
        consecutive_matches = 0;
        if let Some(last) = last_match_index {
          score += (i - last - 1) as f64 * 2.0;
        }
      }
      if is_word_boundary {
        score -= 10.0;
      }
      score += i as f64 * 0.1;
      last_match_index = Some(i);
      query_index += 1;
    }
  }
  if query_index < query_lower.len() {
    return None;
  }
  if query_lower == text_lower {
    score -= 100.0;
  }
  Some(score)
}

pub fn fuzzy_filter<'s, T: Clone, S: AsRef<str>>(
  items: &'s [T],
  query: &str,
  get_text: impl Fn(&'s T) -> S,
) -> Vec<T> {
  let tokens: Vec<FuzzyQuery> = query
    .split_whitespace()
    .map(|token| FuzzyQuery::new(lowercase_chars(token)))
    .collect();
  if tokens.is_empty() {
    return items.to_vec();
  }
  let mut scored: Vec<(T, f64)> = Vec::new();
  for item in items {
    let text: Vec<char> = lowercase_chars(get_text(item).as_ref());
    let mut total = 0.0f64;
    let mut all_match = true;
    for token in &tokens {
      if let Some(score) = token.score(&text) {
        total += score;
      } else {
        all_match = false;
        break;
      }
    }
    if all_match {
      scored.push((item.clone(), total));
    }
  }
  scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
  scored.into_iter().map(|(item, _)| item).collect()
}

#[cfg(test)]
mod tests;
