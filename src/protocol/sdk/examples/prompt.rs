use eukhe_sdk::context::BACKGROUND_CONTEXT;
use eukhe_sdk::{open_session, ModelRequest, SessionConfig, SessionStorage};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let [agent_dir, cwd, model, text] = args.as_slice() else {
    anyhow::bail!("usage: prompt <agent dir> <cwd> <provider/model> <prompt>");
  };
  let (provider, pattern) = model
    .split_once('/')
    .ok_or_else(|| anyhow::anyhow!("model as provider/pattern"))?;
  let cx = &*BACKGROUND_CONTEXT;
  let mut config = SessionConfig::new(
    agent_dir,
    cwd,
    eukhe_sdk::new_session_id(),
    SessionStorage::Memory,
  );
  config.model = Some(ModelRequest {
    provider: Some(provider.to_owned()),
    pattern: pattern.to_owned(),
  });
  let session = open_session(config, cx).await?;
  let conversation = session.main();
  let mut notices = eukhe_sdk::watch_plan_notices(&session);
  let result = async {
    let answer = eukhe_sdk::prompt_answer(&session, &conversation, text, cx).await?;
    println!("{answer}");
    eukhe_sdk::budget_report(&session).await
  }
  .await;
  let closed = session.close(cx).await;
  let report = result?;
  closed?;
  while let Ok(notice) = notices.try_recv() {
    println!("plan_usage {}", serde_json::to_string(&notice)?);
  }
  println!("budget {}", serde_json::to_string(&report)?);
  Ok(())
}
