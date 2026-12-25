use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::EnvTarget;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::ROOT_CONVERSATION_ID;

use super::*;

fn target(cwd: Option<&str>) -> EnvTarget {
  EnvTarget {
    conversation_id: ROOT_CONVERSATION_ID,
    cwd: cwd.map(str::to_owned),
    read: Arc::new(eukhe_durable::session::create_session(
      Arc::new(MemoryStorage::new()),
      eukhe_durable::session::SessionOptions::default(),
    )),
  }
}

#[tokio::test]
async fn env_runs_at_the_agent_cwd_else_the_session_cwd() {
  let factory = env_factory(Path::new("/session"));
  let session = factory(target(None), &BACKGROUND_CONTEXT)
    .await
    .expect("env")
    .expect("some env");
  assert_eq!(session.cwd(), "/session");
  let agent = factory(target(Some("/agent")), &BACKGROUND_CONTEXT)
    .await
    .expect("env")
    .expect("some env");
  assert_eq!(agent.cwd(), "/agent");
  let again = factory(target(Some("/agent")), &BACKGROUND_CONTEXT)
    .await
    .expect("env")
    .expect("some env");
  assert!(Arc::ptr_eq(&agent, &again));
}
