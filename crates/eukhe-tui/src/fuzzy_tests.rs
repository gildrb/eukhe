use super::*;

#[test]
fn matches_subsequences_with_exact_ranked_first() {
  assert_eq!(fuzzy_match("", "anything"), Some(0.0));
  assert!(fuzzy_match("abc", "ab").is_none());
  assert!(fuzzy_match("mod", "model").is_some());
  let exact = fuzzy_match("model", "model").unwrap();
  let partial = fuzzy_match("mdl", "model").unwrap();
  assert!(
    exact < partial,
    "exact {exact} should outrank partial {partial}"
  );
}

#[test]
fn swapped_digit_letter_groups_match() {
  // `compact2` style queries: letters+digits swapped retry.
  assert!(fuzzy_match("model1", "model1").is_some());
  assert!(fuzzy_match("m1", "1m-model").is_some());
}

#[test]
fn filter_ranks_and_keeps_order() {
  let items = vec!["settings", "session", "model"];
  let out = fuzzy_filter(&items, "sess", ToString::to_string);
  assert_eq!(out.first().copied(), Some("session"));
  // Ties keep input order (stable sort).
  let tied = fuzzy_filter(&items, "se", ToString::to_string);
  assert_eq!(tied.first().copied(), Some("settings"));
  // No query: all items in order.
  assert_eq!(fuzzy_filter(&items, "", ToString::to_string), items);
  // Multi-token queries need every token to match.
  assert_eq!(fuzzy_filter(&items, "se zz", ToString::to_string).len(), 0);
}

#[test]
fn filter_matches_aliases_in_search_text() {
  let items = vec![("effort", "effort thinking"), ("export", "export")];
  let out = fuzzy_filter(&items, "think", |(_, text)| text.to_string());
  assert_eq!(out.len(), 1);
  assert_eq!(out[0].0, "effort");
}
