use super::*;

#[test]
fn the_embedded_table_parses_every_row() {
  let metrics = parse_metrics(TABLE).expect("embedded table is valid");
  assert_eq!(metrics.len(), 468);
  assert_eq!(
    metrics.values().filter(|row| row.int.is_some()).count(),
    240
  );
  assert_eq!(
    metrics.values().filter(|row| row.tps.is_some()).count(),
    465
  );
  assert_eq!(
    metrics.get(&("anthropic", "claude-haiku-5-5")),
    Some(&CatalogMetrics {
      int: Some(JsNumber(36.5)),
      tps: Some(JsNumber(254.2)),
    })
  );
  assert_eq!(
    metrics.get(&("amazon-bedrock", "deepseek.v3.2")),
    Some(&CatalogMetrics {
      int: None,
      tps: Some(JsNumber(37.1)),
    })
  );
}

#[test]
fn malformed_rows_are_rejected() {
  assert_eq!(
    parse_metrics("provider\tid\tint\ttps\np\tm\t1\n"),
    Err(TableDefect::Columns { line: 2, found: 3 })
  );
  assert_eq!(
    parse_metrics("provider\tid\tint\ttps\np\tm\t-1\t2\n"),
    Err(TableDefect::InvalidMetric {
      line: 2,
      field: "int",
      raw: "-1",
    })
  );
  assert_eq!(
    parse_metrics("provider\tid\tint\ttps\np\tm\t1\tNaN\n"),
    Err(TableDefect::InvalidMetric {
      line: 2,
      field: "tps",
      raw: "NaN",
    })
  );
  assert_eq!(
    parse_metrics("provider\tid\tint\ttps\np\tm\t1\t2\np\tm\t3\t4\n"),
    Err(TableDefect::DuplicateKey {
      line: 3,
      provider: "p",
      id: "m",
    })
  );
}

fn model(provider: &str, id: &str) -> Model {
  serde_json::from_value(serde_json::json!({
      "id": id, "name": id, "api": "openai-completions", "provider": provider,
      "baseUrl": "https://example.invalid/v1", "reasoning": false, "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000, "maxTokens": 4_096
  }))
  .expect("a model deserializes")
}

#[test]
fn attach_matches_the_exact_provider_and_id() {
  let mut same_id_other_provider = model("other", "claude-haiku-5-5");
  same_id_other_provider.int = Some(JsNumber(1.0));
  same_id_other_provider.tps = Some(JsNumber(2.0));
  let mut models = vec![
    model("anthropic", "claude-haiku-5-5"),
    same_id_other_provider,
    model("amazon-bedrock", "deepseek.v3.2"),
  ];
  attach_all(&mut models);
  assert_eq!(
    (models[0].int, models[0].tps),
    (Some(JsNumber(36.5)), Some(JsNumber(254.2)))
  );
  assert_eq!((models[1].int, models[1].tps), (None, None));
  assert_eq!((models[2].int, models[2].tps), (None, Some(JsNumber(37.1))));
}
