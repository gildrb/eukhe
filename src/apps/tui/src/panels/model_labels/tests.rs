use super::*;

fn model(provider: &str, id: &str, name: &str) -> Model {
  serde_json::from_value(serde_json::json!({
      "id": id, "name": name, "api": "openai-completions", "provider": provider,
      "baseUrl": "https://x.test", "reasoning": false, "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 1000, "maxTokens": 100
  }))
  .expect("model")
}

/// Two labels that differ only in the middle keep the differing part
/// when cut; a label the middle cut already tells apart keeps the
/// middle cut.
#[test]
fn cuts_keep_where_the_rows_differ() {
  let labels = [
    "Thinking Machines: Inkling 2 Preview Edition",
    "Thinking Machines: Inkling 2 Fast Edition",
    "Claude Haiku 5.5",
  ];
  let shared = shared_prefixes(&labels);
  assert_eq!(shared, vec![29, 29, 0]);
  let cuts: Vec<Cow<str>> = labels
    .iter()
    .zip(&shared)
    .map(|(label, shared)| cut_label(label, *shared, 15))
    .collect();
  assert_eq!(
    cuts,
    vec!["...Preview E...", "...Fast Edition", "Claude...ku 5.5"]
  );
  // Room for a lead: the label's start fills it.
  assert_eq!(cut_label(labels[1], 29, 20), "Think...Fast Edition");
  // The middle cut already shows the difference.
  assert_eq!(
    cut_label("Model Alpha Two", 1, 12),
    truncate_middle("Model Alpha Two", 12, ELLIPSIS)
  );
}

#[test]
fn shared_prefixes_skip_duplicates_and_count_whole_clusters() {
  assert_eq!(shared_prefixes(&["abc", "ab", "abc", "ax"]), [2, 2, 2, 1]);
  assert_eq!(shared_prefixes(&["x\r\ny", "x\r\nz", "x\rz"]), [2, 2, 1]);
  assert_eq!(
    shared_prefixes(&["a\u{301}x", "a\u{301}y", "ab"]),
    [1, 1, 0]
  );
}

/// Two models of one provider with the same name show their ids; the
/// same name under another provider stays bare (the provider column
/// tells them apart).
#[test]
fn shared_names_within_a_provider_carry_the_id() {
  let models = [
    model("openai-codex", "gpt-6-sol", "GPT-6 Sol"),
    model("openai-codex", "gpt-6-sol-wm", "GPT-6 Sol"),
    model("openai", "gpt-6-sol", "GPT-6 Sol"),
    model("anthropic", "claude-haiku-5-5", "Claude Haiku 5.5"),
  ];
  assert_eq!(
    row_labels(&models),
    vec![
      "GPT-6 Sol (gpt-6-sol)",
      "GPT-6 Sol (gpt-6-sol-wm)",
      "GPT-6 Sol",
      "Claude Haiku 5.5",
    ]
  );
}
