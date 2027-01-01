use super::{deviations, parse_status, slug, BRANCH_PREFIX};

#[test]
fn slug_keeps_a_few_words_of_the_goal() {
  assert_eq!(slug("Speed up the JSON parser!"), "speed-up-json-parser");
  // A long prompt keeps its first four words, never the whole text.
  let prompt = "Make the test suite of this repository run at least twice as fast \
without breaking anything; measure with `cargo test --release` and keep every test green.";
  assert_eq!(slug(prompt), "make-test-suite-repository");
  // Cut at a word boundary within 32 characters.
  assert_eq!(
    slug("internationalization localization performance regression"),
    "internationalization"
  );
  assert_eq!(
    slug("reduce allocation pressure everywhere"),
    "reduce-allocation-pressure"
  );
  // A first word longer than the bound is cut.
  assert_eq!(slug(&"a".repeat(60)), "a".repeat(32));
  // Punctuation, paths and digits.
  assert_eq!(
    slug("p99 latency of `src/http.rs` -> <5ms!!"),
    "p99-latency-src-http"
  );
  // Accents fold; other scripts separate words.
  assert_eq!(
    slug("Otimizar a função de busca"),
    "otimizar-funcao-de-busca"
  );
  assert_eq!(slug("ускорить парсер JSON 速く"), "json");
  // Empty-ish goals give nothing (the caller names the branch `session`).
  assert_eq!(slug("  --  "), "");
  assert_eq!(slug("速くする"), "");
  // Only filler words: they are kept rather than nothing.
  assert_eq!(slug("to be or"), "to-be-or");
}

/// Every slug makes a branch name git accepts.
#[test]
fn slugs_make_valid_branch_names() {
  for goal in [
    "Speed up the JSON parser!",
    "..lock .lock/@{x}~^:?*[\\",
    "função ação",
    &"x".repeat(200),
    "a--b__c",
  ] {
    let name = format!("{BRANCH_PREFIX}{}-20261113", slug(goal));
    let status = std::process::Command::new("git")
      .args(["check-ref-format", "--branch", &name])
      .output()
      .expect("git runs")
      .status;
    assert!(status.success(), "{name}");
  }
}

#[test]
fn status_lists_both_names_of_a_rename() {
  assert_eq!(
    parse_status(" M src/a.rs\0R  new.rs\0old.rs\0?? bench/x\0?? old.rs\0").unwrap(),
    vec!["src/a.rs", "new.rs", "old.rs", "bench/x"]
  );
}

#[test]
fn deviations_are_outside_scope_or_off_limits() {
  let changed = vec![
    "src/a.rs".to_owned(),
    "docs/x.md".to_owned(),
    "src/gen/b.rs".to_owned(),
  ];
  assert_eq!(
    deviations(&changed, &["./src/".to_owned()], &["src/gen".to_owned()]),
    vec!["docs/x.md", "src/gen/b.rs"]
  );
  assert_eq!(deviations(&changed, &[], &[]), Vec::<String>::new());
}
