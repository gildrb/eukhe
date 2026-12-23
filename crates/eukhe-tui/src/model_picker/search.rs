use crate::fuzzy::FuzzyQuery;
use eukhe_types::ai::Model;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MatchQuality {
  ExactShortId,
  ExactFullId,
  PrefixOrToken,
  Fuzzy,
}

pub(super) struct SearchMatch {
  pub(super) quality: MatchQuality,
  pub(super) score: f64,
}

fn normalize_search_text(value: &str) -> Vec<char> {
  value
    .to_lowercase()
    .chars()
    .filter(|c| !matches!(c, ' ' | '\t' | '-' | '_' | '.' | ':' | '/'))
    .collect()
}

#[derive(Debug)]
pub(super) struct SearchFields {
  fields: [Vec<char>; 5],
  tokens: Vec<Vec<char>>,
}

impl SearchFields {
  pub(super) fn new(model: &Model) -> Self {
    let id: &str = &model.id;
    let short_id = id.rsplit('/').next().unwrap_or(id);
    let full_id = format!("{}/{}", model.provider, id);
    let raw = [
      short_id,
      id,
      full_id.as_str(),
      &model.name,
      model.provider.as_str(),
    ];
    SearchFields {
      fields: raw.map(normalize_search_text),
      tokens: raw
        .iter()
        .flat_map(|field| field.split([' ', '/', '_', '-']).map(normalize_search_text))
        .filter(|token| !token.is_empty())
        .collect(),
    }
  }
}

pub(super) struct SearchQuery {
  normalized: Vec<char>,
  tokens: Vec<FuzzyQuery>,
}

impl SearchQuery {
  pub(super) fn new(query: &str) -> Option<Self> {
    let normalized = normalize_search_text(query);
    let tokens: Vec<FuzzyQuery> = query
      .split_whitespace()
      .map(normalize_search_text)
      .filter(|token| !token.is_empty())
      .map(FuzzyQuery::new)
      .collect();
    (!tokens.is_empty()).then_some(SearchQuery { normalized, tokens })
  }
}

pub(super) fn score_model_search(
  fields: &SearchFields,
  query: &SearchQuery,
) -> Option<SearchMatch> {
  let [short_id, id, full_id, ..] = &fields.fields;
  if *short_id == query.normalized {
    return Some(SearchMatch {
      quality: MatchQuality::ExactShortId,
      score: 0.0,
    });
  }
  if *id == query.normalized || *full_id == query.normalized {
    return Some(SearchMatch {
      quality: MatchQuality::ExactFullId,
      score: 0.0,
    });
  }
  // TS `getBestFuzzyScore`: every token must fuzzy-match some field;
  // the score is the sum of each token's best field.
  let mut score = 0.0;
  for token in &query.tokens {
    score += fields
      .fields
      .iter()
      .filter_map(|field| token.score(field))
      .reduce(f64::min)?;
  }
  let is_prefix_or_token = query.tokens.iter().all(|token| {
    let token = token.chars();
    fields.fields.iter().any(|field| field.starts_with(token))
      || fields.tokens.iter().any(|field| field.starts_with(token))
  });
  Some(SearchMatch {
    quality: if is_prefix_or_token {
      MatchQuality::PrefixOrToken
    } else {
      MatchQuality::Fuzzy
    },
    score,
  })
}
