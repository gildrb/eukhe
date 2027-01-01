use serde_json::json;

use super::*;
use crate::resources::settings::cvar::{registry, Set, Sets};

const SESSION: &str = "anthropic/claude-sonnet";

fn cvars(sets: &[(&str, Value)]) -> Cvars {
  Cvars::new(
    registry(),
    Sets(
      sets
        .iter()
        .map(|(id, value)| Set {
          id: (*id).to_owned(),
          value: value.clone(),
        })
        .collect(),
    ),
  )
}

fn settings(primary: &str, fallback: FallbackChain) -> RoleSettings {
  RoleSettings {
    primary: primary.to_owned(),
    fallback,
  }
}

fn local(id: &str) -> Candidate {
  Candidate::Local(id.to_owned())
}

#[test]
fn role_settings_read_the_cvars() {
  let configured = cvars(&[
    ("modelRoles.tiny", json!("local/lfm2.5-230m")),
    ("retry.fallbackChains.tiny", json!([])),
    (
      "retry.fallbackChains.judge",
      json!(["local/lfm2.5-350m", " ", SESSION]),
    ),
    ("retry.fallbackChains.translate", json!("not a list")),
  ]);
  assert_eq!(
    Role::ALL.map(|role| role_settings(&configured, role)),
    [
      settings("local/lfm2.5-230m", FallbackChain::Explicit(Vec::new())),
      settings(
        "",
        FallbackChain::Explicit(vec!["local/lfm2.5-350m".to_owned(), SESSION.to_owned()])
      ),
      settings("", FallbackChain::Unset),
      settings("", FallbackChain::Unset),
      settings("", FallbackChain::Unset),
    ]
  );
}

#[test]
fn engine_options_and_switches_read_the_cvars() {
  let defaults = cvars(&[]);
  let configured = cvars(&[
    ("providers.tinyModelDevice", json!("cuda")),
    ("providers.tinyModelDtype", json!("fp16")),
    (
      "providers.tinyRuntimeLibrary",
      json!("/lib/libonnxruntime.so"),
    ),
    ("titles.generate", json!(false)),
    ("tts.localVoice", json!("bf_emma")),
  ]);
  assert_eq!(
    (
      engine_options(&defaults),
      titles_enabled(&defaults),
      local_voice(&defaults),
      engine_options(&configured),
      titles_enabled(&configured),
      local_voice(&configured),
    ),
    (
      EngineOptions {
        device: Device::Cpu,
        dtype: String::new(),
        runtime_library: PathBuf::new(),
      },
      true,
      "af_heart".to_owned(),
      EngineOptions {
        device: Device::Other("cuda".to_owned()),
        dtype: "fp16".to_owned(),
        runtime_library: PathBuf::from("/lib/libonnxruntime.so"),
      },
      false,
      "bf_emma".to_owned(),
    )
  );
}

#[test]
fn an_explicit_empty_chain_keeps_an_uninstalled_local_primary_unavailable() {
  let role = settings("local/lfm2.5-230m", FallbackChain::Explicit(Vec::new()));
  assert_eq!(
    resolve_with(Role::Tiny, &role, SESSION, |_| false),
    Pick::Unavailable
  );
}

#[test]
fn an_unset_chain_with_nothing_installed_uses_the_session_model() {
  let role = settings("", FallbackChain::Unset);
  assert_eq!(
    resolve_with(Role::Tiny, &role, SESSION, |_| false),
    Pick::Use(Candidate::Remote(SESSION.to_owned()))
  );
}

#[test]
fn the_first_installed_local_model_comes_first() {
  let role = settings("", FallbackChain::Unset);
  assert_eq!(
    (
      eukhe_tiny::chain(Role::Translate, &role, SESSION),
      resolve_with(Role::Translate, &role, SESSION, |model| {
        model.id == "lfm2.5-230m"
      }),
      resolve_with(Role::Translate, &role, SESSION, |_| true),
      resolve_with(Role::Tiny, &role, SESSION, |_| true),
      resolve_with(Role::Dictation, &role, SESSION, |model| {
        model.id == "whisper-small"
      }),
    ),
    (
      vec![
        local("lfm2.5-350m"),
        local("lfm2.5-230m"),
        Candidate::Remote(SESSION.to_owned()),
      ],
      Pick::Use(local("lfm2.5-230m")),
      Pick::Use(local("lfm2.5-350m")),
      Pick::Use(local("lfm2.5-230m")),
      Pick::Use(local("whisper-small")),
    )
  );
}

#[test]
fn a_pick_never_leaves_the_chain() {
  let other_remote = settings(
    "",
    FallbackChain::Explicit(vec!["openai/gpt-5".to_owned(), "local/nope".to_owned()]),
  );
  let unset = settings("", FallbackChain::Unset);
  assert_eq!(
    (
      resolve_with(Role::Judge, &other_remote, SESSION, |_| true),
      resolve_with(Role::Speech, &unset, SESSION, |_| false),
      resolve_with(Role::Tiny, &unset, "", |_| false),
    ),
    (Pick::Unavailable, Pick::Unavailable, Pick::Unavailable)
  );
}

#[cfg(target_os = "linux")]
#[test]
fn a_replaced_executable_still_spawns_its_tiny_worker() {
  const CHILD: &str = "EUKHE_TINY_REPLACED_EXE_CHILD";
  if std::env::var_os(CHILD).is_some() {
    const ESTALE: i32 = 116;
    std::fs::remove_file(std::env::current_exe().unwrap()).unwrap();
    let worker = worker_exe().unwrap();
    let status = match std::process::Command::new(&worker)
      .arg("--list")
      .stdout(std::process::Stdio::null())
      .status()
    {
      Ok(status) => status,
      Err(error) if error.raw_os_error() == Some(ESTALE) => {
        eprintln!("skipped: {worker:?} is stale on this filesystem");
        return;
      }
      Err(error) => panic!("spawn the tiny worker {worker:?}: {error}"),
    };
    assert!(status.success(), "{worker:?} --list: {status}");
    return;
  }
  let own = std::env::current_exe().unwrap();
  let dir = tempfile::Builder::new()
    .prefix("replaced-exe")
    .tempdir_in(own.parent().unwrap())
    .unwrap();
  let copy = dir.path().join("eukhe");
  std::fs::copy(&own, &copy).unwrap();
  let (_, name) = concat!(
    module_path!(),
    "::a_replaced_executable_still_spawns_its_tiny_worker"
  )
  .split_once("::")
  .expect("test module path");
  let output = std::process::Command::new(&copy)
    .args(["--exact", name, "--nocapture", "--test-threads=1"])
    .env(CHILD, "1")
    .output()
    .unwrap();
  let stdout = String::from_utf8_lossy(&output.stdout);
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    output.status.success() && stdout.contains("1 passed"),
    "the replaced copy failed: {}\n{stdout}\n{stderr}",
    output.status
  );
}

#[test]
fn a_judgment_reply_is_the_labeled_answer() {
  use eukhe_types::pi_ai::{
    ClassifierAnswer, ClassifierBoolCriteria, ClassifierQuestion, IndexMap,
  };

  let kind = ClassifierQuestion::Choice {
    instructions: "What kind of change?".to_owned(),
    criteria: IndexMap::from_iter([
      ("bug".to_owned(), String::new()),
      ("feature".to_owned(), String::new()),
    ]),
  };
  let done = ClassifierQuestion::Bool {
    instructions: "Is it done?".to_owned(),
    criteria: ClassifierBoolCriteria {
      when_true: "finished".to_owned(),
      when_false: "not finished".to_owned(),
    },
  };
  let ab = vec!["A".to_owned(), "B".to_owned()];
  let kinds = vec!["bug".to_owned(), "feature".to_owned()];
  let yes_no = vec!["Yes".to_owned(), "No".to_owned()];
  let bools = vec!["true".to_owned(), "false".to_owned()];
  let complete = |text: &str| eukhe_tiny::ChatReply {
    text: text.to_owned(),
    stop: eukhe_tiny::StopReason::Eos,
  };
  let truncated = eukhe_tiny::ChatReply {
    stop: eukhe_tiny::StopReason::Length,
    ..complete("Yes")
  };
  assert_eq!(
    judge::answer_from_reply(&done, &yes_no, &bools, &truncated),
    None
  );
  assert_eq!(
    (
      judge::answer_from_reply(&kind, &ab, &kinds, &complete("B")),
      judge::answer_from_reply(&done, &yes_no, &bools, &complete("YES")),
      judge::answer_from_reply(&done, &yes_no, &bools, &complete("Yes.")),
      judge::answer_from_reply(&done, &yes_no, &bools, &complete("Yes No")),
      judge::answer_from_reply(&done, &yes_no, &bools, &complete("maybe")),
    ),
    (
      Some(ClassifierAnswer::Choice {
        choice: "feature".to_owned(),
        probabilities: IndexMap::from_iter([("bug".to_owned(), 0.0), ("feature".to_owned(), 1.0),]),
        confidence: 1.0,
      }),
      Some(ClassifierAnswer::Bool { probability: 1.0 }),
      None,
      None,
      None,
    )
  );
}
