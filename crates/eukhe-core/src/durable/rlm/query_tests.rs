use super::*;

#[test]
fn a_batch_payload_reads_its_shared_contexts() {
  let calls = read_calls(&json!({
      "calls": [
          { "prompt": "a", "context": 0, "max_bytes": 3 },
          { "prompt": "bb", "context": 0, "thinking": "low", "model": "p/m" },
          { "prompt": "c" },
      ],
      "contexts": ["héllo"],
  }))
  .unwrap();
  assert_eq!(
    calls.iter().map(QueryCall::size).collect::<Vec<_>>(),
    vec![7, 8, 1]
  );
  assert_eq!(
    (
      calls[0].max_bytes,
      calls[1].thinking,
      calls[1].model.as_deref()
    ),
    (Some(3), Some(ThinkingLevel::Low), Some("p/m"))
  );
  assert_eq!(
    read_calls(&json!({ "calls": [{ "prompt": "a", "context": 1 }], "contexts": [] }))
      .err()
      .map(|error| error.to_string()),
    Some("rlm.query_batch call 0: context must index contexts".to_owned())
  );
  assert_eq!(
    read_calls(&json!({ "calls": [{ "prompt": "a", "colour": 1 }] }))
      .err()
      .map(|error| error.to_string()),
    Some("rlm.query_batch call 0: unsupported keys: colour".to_owned())
  );
}
