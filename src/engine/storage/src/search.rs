use std::collections::HashMap;

use eukhe_bend::rules::text_match::{Choice, Matches};
use indexmap::IndexSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchDocument {
  pub name: String,
  pub text: String,
}

#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
  let mut terms = Vec::new();
  for word in text
    .split(|c: char| !c.is_alphanumeric())
    .filter(|word| !word.is_empty())
  {
    let mut start = 0;
    let mut chars = word.char_indices().peekable();
    let mut previous = None::<char>;
    while let Some((index, c)) = chars.next() {
      if c.is_uppercase()
        && previous.is_some_and(|prev| {
          prev.is_lowercase()
            || prev.is_numeric()
            || (prev.is_uppercase() && chars.peek().is_some_and(|(_, next)| next.is_lowercase()))
        })
      {
        terms.push(word[start..index].to_lowercase());
        start = index;
      }
      previous = Some(c);
    }
    terms.push(word[start..].to_lowercase());
  }
  terms
}

fn resolve<'a>(term: &str, vocabulary: &[&'a str]) -> Result<Option<&'a str>, eukhe_bend::Error> {
  let suffix = &vocabulary[vocabulary.partition_point(|&word| word < term)..];
  let exact = suffix.first().copied().filter(|&word| word == term);
  let alternatives = &suffix[usize::from(exact.is_some())..];
  let evidence = Matches {
    exact: usize::from(exact.is_some()),
    alternate: alternatives.partition_point(|word| word.starts_with(term)),
  };
  Ok(match Choice::try_from(evidence)? {
    Choice::Exact => exact,
    Choice::Alternate => alternatives.first().copied(),
    Choice::Abstain => None,
  })
}

#[expect(
  clippy::cast_precision_loss,
  reason = "term and document counts stay far below 2^52, where `f64` is exact"
)]
fn as_f64(count: usize) -> f64 {
  count as f64
}

pub(crate) fn rank_documents(
  query: &str,
  documents: &[SearchDocument],
  limit: usize,
) -> Result<Vec<String>, eukhe_bend::Error> {
  const K1: f64 = 1.2;
  const B: f64 = 0.75;
  let terms: IndexSet<_> = tokenize(query).into_iter().collect();
  if terms.is_empty() || documents.is_empty() || limit == 0 {
    return Ok(Vec::new());
  }
  let term_counts: Vec<HashMap<String, usize>> = documents
    .iter()
    .map(|document| {
      let mut counts = HashMap::new();
      for term in tokenize(&document.text) {
        *counts.entry(term).or_insert(0) += 1;
      }
      counts
    })
    .collect();
  let mut vocabulary: Vec<_> = term_counts
    .iter()
    .flat_map(HashMap::keys)
    .map(String::as_str)
    .collect();
  vocabulary.sort_unstable();
  vocabulary.dedup();
  let mut query_terms = IndexSet::new();
  for term in terms {
    if let Some(word) = resolve(&term, &vocabulary)? {
      query_terms.insert(word);
    }
  }
  if query_terms.is_empty() {
    return Ok(Vec::new());
  }
  let lengths: Vec<f64> = term_counts
    .iter()
    .map(|counts| as_f64(counts.values().sum::<usize>()))
    .collect();
  let total: f64 = lengths.iter().sum();
  let average_length = total / as_f64(documents.len());
  let document_count = as_f64(documents.len());
  let idf: Vec<f64> = query_terms
    .iter()
    .map(|&term| {
      let frequency = as_f64(
        term_counts
          .iter()
          .filter(|counts| counts.contains_key(term))
          .count(),
      );
      (1.0 + (document_count - frequency + 0.5) / (frequency + 0.5)).ln()
    })
    .collect();
  let mut matches: Vec<(&str, f64)> = Vec::new();
  for (index, document) in documents.iter().enumerate() {
    let mut score = 0.0;
    for (&term, term_idf) in query_terms.iter().zip(&idf) {
      let Some(&count) = term_counts[index].get(term) else {
        continue;
      };
      let count = as_f64(count);
      let norm = K1 * (1.0 - B + (B * lengths[index]) / average_length);
      score += term_idf * ((count * (K1 + 1.0)) / (count + norm));
    }
    if score > 0.0 {
      matches.push((document.name.as_str(), score));
    }
  }
  matches.sort_by(|left, right| right.1.total_cmp(&left.1));
  Ok(
    matches
      .into_iter()
      .take(limit)
      .map(|(name, _)| name.to_owned())
      .collect(),
  )
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
