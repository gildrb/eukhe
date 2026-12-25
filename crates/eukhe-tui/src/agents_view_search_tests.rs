use super::*;

fn targets() -> SessionSearchText {
  SessionSearchText {
    // One word: tier comparisons below stay single-token queries.
    name: "gatewayworker".to_string(),
    id: "01a0b6b3-2e8d-71ab-b1c2-2a7db1bf8077".to_string(),
    cwd: "/home/dev/work/eukhe".to_string(),
  }
}

fn score(query: &str) -> Option<f64> {
  score_search(&targets(), &parse_search_query(query))
}

#[test]
fn name_exact_outranks_prefix_outranks_substring_outranks_fuzzy() {
  // Single-token queries: a whitespace query tokenizes and sums.
  let exact = score("gatewayworker").expect("exact name matches");
  let prefix = score("gatewaywork").expect("name prefix matches");
  let substring = score("tewaywor").expect("name substring matches");
  let fuzzy = score("gtwwr").expect("name fuzzy matches");
  assert!(exact < prefix, "exact {exact} < prefix {prefix}");
  assert!(
    prefix < substring,
    "prefix {prefix} < substring {substring}"
  );
  assert!(substring < fuzzy, "substring {substring} < fuzzy {fuzzy}");
}

#[test]
fn shorter_prefix_wins() {
  let short = score_search(
    &SessionSearchText {
      name: "run books".to_string(),
      ..targets()
    },
    &parse_search_query("run"),
  );
  let long = score_search(
    &SessionSearchText {
      name: "runway cleanup crew".to_string(),
      ..targets()
    },
    &parse_search_query("run"),
  );
  let (short, long) = (short.expect("matches"), long.expect("matches"));
  assert!(short < long, "shorter label {short} < longer {long}");
}

#[test]
fn the_session_id_targets_by_paste_prefix_and_fragment() {
  assert!(score("01a0b6b3").is_some(), "pasted uuid prefix matches");
  // The name is primary: a name fuzzy match outranks a bare id
  // fragment; only the identity paste outranks the name.
  let fragment = score("b1c2").expect("middle fragment matches");
  let name_fuzzy = score("gtwy").expect("name fuzzy matches");
  assert!(
    name_fuzzy < fragment,
    "name fuzzy {name_fuzzy} outranks id fragment {fragment}"
  );
  let identity = score("01a0b6b3-2e8d-71ab-b1c2-2a7db1bf8077").expect("full id matches");
  let name_exact = score("gateway worker").expect("exact name matches");
  assert!(
    identity < name_exact,
    "the pasted identity {identity} outranks the name exact {name_exact}"
  );
}

#[test]
fn the_cwd_targets_basename_first() {
  assert!(score("eukhe").is_some(), "cwd basename matches");
  assert!(score("dev/work").is_some(), "cwd path fragments match");
}

#[test]
fn transcript_and_roster_fields_never_match() {
  // The corpus is name + id + cwd only: first messages, transcript
  // text, and session paths have no tier to hit.
  for query in ["backoff", "deploy", "sessions", "jsonl"] {
    assert!(
      score(query).is_none(),
      "{query:?} matches nothing in the restricted corpus"
    );
  }
}

#[test]
fn every_token_must_match_and_phrases_stay_contiguous() {
  let both = score("gatewaywork 01a0");
  assert!(both.is_some(), "tokens may match different targets");
  assert!(
    score("gatewaywork zebra").is_none(),
    "all tokens must match"
  );
  let phrase = parse_search_query(r#""gatewaywork" 01a0"#);
  assert!(score_search(&targets(), &phrase).is_some(), "phrases match");
  let split_phrase = parse_search_query(r#""workgateway""#);
  assert!(
    score_search(&targets(), &split_phrase).is_none(),
    "phrases are contiguous substrings, not fuzzy"
  );
}

#[test]
fn regex_mode_searches_the_same_restricted_corpus() {
  let hit = parse_search_query("re:gateway.*worker");
  assert!(score_search(&targets(), &hit).is_some());
  let transcript_only = parse_search_query("re:backoff");
  assert!(score_search(&targets(), &transcript_only).is_none());
  let invalid = parse_search_query("re:[");
  assert!(score_search(&targets(), &invalid).is_none());
}

#[test]
fn an_empty_query_matches_everything_at_zero() {
  assert_eq!(score(""), Some(0.0));
}

#[test]
fn fuzzy_keeps_the_strict_ceiling() {
  // A sprawling subsequence over a long name scores past the strict
  // ceiling and rejects (TS `STRICT_FUZZY_MAX_TOKEN_SCORE`).
  let sprawled = SessionSearchText {
    name: "primary agent session worker running in the forest temple of doom".to_string(),
    ..targets()
  };
  assert!(
    score_search(&sprawled, &parse_search_query("podm")).is_none(),
    "weak sprawling fuzzy matches reject"
  );
  // A compact subsequence still reaches the fuzzy tier.
  assert!(
    score_search(&sprawled, &parse_search_query("prm")).is_some(),
    "compact fuzzy matches stay"
  );
}

#[test]
fn the_worst_token_tier_decides_multi_token_ranking() {
  let strong = SessionSearchText {
    name: "gw x 01a0b6b3".to_string(),
    id: "ffff0000".to_string(),
    cwd: "/home/u/ops".to_string(),
  };
  let weak = SessionSearchText {
    name: "gateway worker".to_string(),
    id: "01a0b6b3".to_string(),
    cwd: "/home/u/ops".to_string(),
  };
  let parsed = parse_search_query("01a0b6b3 gw");
  let strong_score = score_search(&strong, &parsed).expect("the name record matches");
  let weak_score = score_search(&weak, &parsed).expect("the id-paste record matches");
  assert!(
    strong_score < weak_score,
    "the worst token's tier decides: {strong_score} < {weak_score}"
  );
}

#[test]
fn long_fuzzy_hits_stay_inside_their_tier() {
  let query = parse_search_query(&format!("{}q", "x".repeat(500)));
  let exact = SessionSearchText {
    name: format!("{}q", "x".repeat(500)),
    ..targets()
  };
  let sprawl = SessionSearchText {
    name: format!("{}{}zq", "y".repeat(10), "x".repeat(500)),
    ..targets()
  };
  let exact_score = score_search(&exact, &query).expect("the exact name matches");
  let sprawl_score = score_search(&sprawl, &query).expect("the sprawling fuzzy match");
  assert!(
    (TIER_STRIDE..4.0 * TIER_STRIDE).contains(&exact_score),
    "the name-exact tier stays under the fuzzy tier: {exact_score}"
  );
  assert!(
    sprawl_score >= 4.0 * TIER_STRIDE,
    "the sprawling fuzzy match stays inside tier 4: {sprawl_score}"
  );
  assert!(exact_score < sprawl_score);
}

#[test]
fn pathological_re_patterns_stop_at_the_backtrack_budget() {
  let near_miss = SessionSearchText {
    name: format!("{}b", "a".repeat(40)),
    id: "fff-fff".to_string(),
    cwd: "/tmp".to_string(),
  };
  let parsed = parse_search_query("re:(a+)+$");
  assert!(
    score_search(&near_miss, &parsed).is_none(),
    "a blown backtrack budget matches nothing"
  );
  // The budget does not narrow the feature set: lookarounds still
  // run through the fancy engine and match.
  let lookahead = parse_search_query("re:gateway(?=worker)");
  assert!(score_search(&targets(), &lookahead).is_some());
}
