use super::{Api, KnownApi, ProviderId};

#[test]
fn api_round_trips_known_and_unknown_words() {
  let known: Api = serde_json::from_str("\"openai-completions\"").expect("known api");
  assert_eq!(known, Api::Known(KnownApi::OpenAICompletions));
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"openai-completions\""
  );
  let unknown: Api = serde_json::from_str("\"my-proxy\"").expect("unknown api");
  assert_eq!(unknown, Api::Other("my-proxy".to_owned()));
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"my-proxy\""
  );
}

#[test]
fn provider_round_trips_known_and_unknown_words() {
  let known: ProviderId = serde_json::from_str("\"anthropic\"").expect("known provider");
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"anthropic\""
  );
  let unknown: ProviderId = serde_json::from_str("\"my-gateway\"").expect("unknown provider");
  assert_eq!(unknown, ProviderId::Other("my-gateway".to_owned()));
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"my-gateway\""
  );
}
