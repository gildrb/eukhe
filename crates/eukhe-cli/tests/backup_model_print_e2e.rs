use std::path::Path;
use std::process::Output;

#[path = "support/durable_store.rs"]
mod durable_store;
#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "support/provider_mock.rs"]
mod provider_mock;

use durable_store::{read_transcript, session_dirs};
use eukhe::{eukhe_command, scrub_provider_keys};
use provider_mock::{answer, Dialect, ProviderMock};

const OAUTH_REJECTED: &str = r#"{"type":"error","error":{"type":"permission_error","message":"403 oauth_not_allowed_for_organization: this organization may not use OAuth sign-in"}}"#;

const QUOTA_SPENT: &str = r#"{"type":"error","error":{"type":"insufficient_quota","message":"insufficient_quota: You have exceeded your quota"}}"#;

fn run(home: &Path, args: &[&str]) -> String {
  let output = run_raw(home, args);
  assert!(
    output.status.success(),
    "eukhe {args:?} failed: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  String::from_utf8_lossy(&output.stdout).into_owned()
}

fn run_raw(home: &Path, args: &[&str]) -> Output {
  let mut command = eukhe_command();
  scrub_provider_keys(&mut command);
  command
    .args(args)
    .env("HOME", home)
    .env("TMPDIR", home)
    .env("EUKHE_CODING_AGENT_DIR", home.join("agent"))
    .env("EUKHE_DAEMON_SOCKET", home.join("daemon.sock"))
    .env_remove("EUKHE_FAUX_SCRIPT")
    .env_remove("RLM_DEPTH")
    .current_dir(home)
    .output()
    .expect("the eukhe binary runs")
}

fn home_with(
  fail_status: u16,
  fail_body: &str,
  backups: &str,
) -> (tempfile::TempDir, ProviderMock) {
  let home = tempfile::TempDir::new().expect("temp home");
  let mock = ProviderMock::start();
  mock.fail_dialect(Dialect::AnthropicMessages, fail_status, fail_body);
  std::fs::create_dir_all(home.path().join("agent")).expect("agent dir");
  std::fs::write(
    home.path().join("agent/models.json"),
    mock.models_json().to_string(),
  )
  .expect("write models.json");
  std::fs::write(
    home.path().join("agent/settings.json"),
    format!(r#"{{"model":{{"backups":[{backups}]}}}}"#),
  )
  .expect("write settings.json");
  (home, mock)
}

fn count(log: &[provider_mock::Logged], dialect: Dialect) -> usize {
  log
    .iter()
    .filter(|logged| logged.dialect == dialect)
    .count()
}

#[test]
fn an_auth_rejected_primary_switches_to_its_backup() {
  let (home, mock) = home_with(403, OAUTH_REJECTED, r#""mock-openai/gpt-mock""#);

  let first = run(
    home.path(),
    &[
      "-p",
      "--provider",
      "mock-anthropic",
      "--model",
      "claude-mock",
      "List the files.",
    ],
  );
  let second = run(home.path(), &["-c", "-p", "List them again."]);

  assert_eq!(first, format!("{}\n", answer(3)));
  assert_eq!(second, format!("{}\n", answer(6)));
  let log = mock.log();
  assert_eq!(
    count(&log, Dialect::AnthropicMessages),
    2,
    "one dead send per run"
  );
  assert_eq!(
    count(&log, Dialect::OpenAiResponses),
    4,
    "the backup served both turns"
  );

  let sessions = home.path().join("agent/sessions");
  let storage = session_dirs(&sessions)
    .into_iter()
    .next()
    .expect("the session's durable storage");
  let transcript = read_transcript(&storage);
  let notices = transcript.custom_rows("eukhe.model_backup_switch");
  assert_eq!(notices.len(), 2, "one notice per switch");
  for notice in notices {
    let content = serde_json::to_string(&notice["content"]).expect("notice content");
    assert!(
      content
        .contains("switched to gpt-mock (mock-openai) because the provider rejected the sign-in"),
      "the switch notice names the backup and the reason: {content}"
    );
  }
}

#[test]
fn a_usage_limited_primary_switches_to_its_backup() {
  let (home, mock) = home_with(429, QUOTA_SPENT, r#""mock-openai/gpt-mock""#);

  let first = run(
    home.path(),
    &[
      "-p",
      "--provider",
      "mock-anthropic",
      "--model",
      "claude-mock",
      "List the files.",
    ],
  );

  assert_eq!(first, format!("{}\n", answer(3)));
  let log = mock.log();
  assert_eq!(count(&log, Dialect::AnthropicMessages), 1);
  assert_eq!(count(&log, Dialect::OpenAiResponses), 2);
  let sessions = home.path().join("agent/sessions");
  let storage = session_dirs(&sessions)
    .into_iter()
    .next()
    .expect("the session's durable storage");
  let transcript = read_transcript(&storage);
  let notices = transcript.custom_rows("eukhe.model_backup_switch");
  assert_eq!(notices.len(), 1);
  let content = serde_json::to_string(&notices[0]["content"]).expect("notice content");
  assert!(
    content.contains("switched to gpt-mock (mock-openai) because its usage limit was exhausted"),
    "the switch notice names the backup and the reason: {content}"
  );
}

#[test]
fn an_all_dead_chain_ends_once_on_the_original_error() {
  let (home, mock) = home_with(429, QUOTA_SPENT, r#""mock-openai/gpt-mock""#);
  mock.fail_dialect(Dialect::OpenAiResponses, 429, QUOTA_SPENT);

  let output = run_raw(
    home.path(),
    &[
      "-p",
      "--provider",
      "mock-anthropic",
      "--model",
      "claude-mock",
      "List the files.",
    ],
  );

  assert!(
    !output.status.success(),
    "an all-dead chain surfaces the failure"
  );
  let log = mock.log();
  assert_eq!(count(&log, Dialect::AnthropicMessages), 1);
  assert_eq!(count(&log, Dialect::OpenAiResponses), 1);
  let printed = format!(
    "{}{}",
    String::from_utf8_lossy(&output.stdout),
    String::from_utf8_lossy(&output.stderr)
  );
  assert!(
    printed.contains("insufficient_quota"),
    "the original error is surfaced: {printed}"
  );
}
