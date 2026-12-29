use serde_json::json;

use super::*;
use crate::capabilities::mock_server::{headers, model, options, serve, Recorded, Reply};

#[tokio::test]
async fn usage_reads_the_balance_endpoint() {
  let (root, server) = serve(vec![Reply::ok(json!({
      "is_available": true,
      "balance_infos": [{
          "currency": "USD",
          "total_balance": "110.00",
          "granted_balance": "10.00",
          "topped_up_balance": "100.00"
      }]
  }))])
  .await;
  let model = model("deepseek", "openai-completions", "deepseek-chat", &root);
  let usage = usage(&model, &options("ds-key")).await.expect("usage");
  assert_eq!(
    usage,
    AccountUsage::Balance {
      available: true,
      balances: vec![Balance {
        currency: "USD".to_owned(),
        total: "110.00".to_owned(),
        granted: "10.00".to_owned(),
        topped_up: "100.00".to_owned(),
      }],
    }
  );
  assert_eq!(
    server.await.expect("server"),
    vec![Recorded {
      method: "GET".to_owned(),
      path: "/user/balance".to_owned(),
      headers: headers([
        ("accept", "application/json"),
        ("authorization", "Bearer ds-key"),
      ]),
      body: None,
    }]
  );
}
