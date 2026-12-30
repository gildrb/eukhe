use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, FauxAssistantMessageOptions, FauxResponseStep,
  RegisterFauxProviderOptions,
};
use eukhe_ai::utils::text::get_system_message_text;
use eukhe_ai::utils::transcript::{get_current_system_message, get_current_tools};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::types::{InputSubmissionDraft, ModelRef};
use eukhe_types::pi_ai::Tool;

use crate::resources::packages::get_bundled_skills_dir;
use crate::session::memory::{Memory, ResponseStarted, Summarizer, SummarizerFuture};
use crate::session::{open_session, SessionConfig, SessionStorage};

const PROMPT_BUDGET_BYTES: usize = 22_564;

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

struct NoSummarizer;

impl Summarizer for NoSummarizer {
  fn complete(
    &self,
    _context: eukhe_types::pi_ai::Context,
    _started: ResponseStarted,
  ) -> SummarizerFuture {
    Box::pin(async { Err(anyhow::anyhow!("no model in this test")) })
  }
}

type Sent = Arc<Mutex<Option<(String, Vec<Tool>)>>>;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_default_root_request_stays_within_the_prompt_budget() {
  let (total, report) = default_root_request(Kernel::Available).await;
  eprintln!("{report}");
  assert!(
    total <= PROMPT_BUDGET_BYTES,
    "a default root request sends {total} bytes of eukhe's own prompt, past the budget of \
         {PROMPT_BUDGET_BYTES}: {report}"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unavailable_kernel_does_not_grow_the_prompt() {
  let (available, available_report) = default_root_request(Kernel::Available).await;
  let (unavailable, unavailable_report) = default_root_request(Kernel::Unavailable).await;
  eprintln!("available: {available_report}\nunavailable: {unavailable_report}");
  assert!(
    unavailable <= available,
    "an unavailable kernel grows the prompt from {available} to {unavailable} bytes: \
         {unavailable_report}"
  );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kernel {
  Available,
  Unavailable,
}

struct EnvVar(&'static str, Option<std::ffi::OsString>);

impl EnvVar {
  fn set(name: &'static str, value: Option<&std::ffi::OsStr>) -> Self {
    let old = std::env::var_os(name);
    match value {
      Some(value) => std::env::set_var(name, value),
      None => std::env::remove_var(name),
    }
    Self(name, old)
  }
}

impl Drop for EnvVar {
  fn drop(&mut self) {
    match &self.1 {
      Some(value) => std::env::set_var(self.0, value),
      None => std::env::remove_var(self.0),
    }
  }
}

async fn default_root_request(kernel: Kernel) -> (usize, String) {
  let _env_lock = crate::execution::kernel::bootstrap::KERNEL_ENV_LOCK
    .lock()
    .await;
  let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
  let _package_dir = EnvVar::set("EUKHE_PACKAGE_DIR", Some(checkout.as_os_str()));
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  let cwd = dir.path().join("project");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(&cwd).expect("cwd");
  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  let sent: Sent = Arc::default();
  let capture = Arc::clone(&sent);
  faux.set_responses(vec![FauxResponseStep::factory(move |context, _, _, _| {
    let messages = context.messages();
    let system = get_current_system_message(messages).expect("a system prompt");
    *capture.lock().unwrap_or_else(PoisonError::into_inner) = Some((
      get_system_message_text(&system),
      get_current_tools(messages),
    ));
    Ok(faux_assistant_message(
      "ok",
      FauxAssistantMessageOptions::default(),
    ))
  })]);
  let model = faux.get_model();
  let mut config = SessionConfig::new(
    &agent_dir,
    &cwd,
    "0192a000-0000-7000-8000-0000000000b1",
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(
    ModelRef {
      provider: model.provider.as_str().to_owned(),
      model_id: model.id.to_string(),
    }
    .into(),
  );
  config.memory = Some(
    Memory::open(agent_dir.join("chat"), Arc::new(NoSummarizer))
      .await
      .expect("memory"),
  );
  let _env = (kernel == Kernel::Unavailable).then(|| {
    config.kernel_python = None;
    let kernel_dir = dir.path().join("no-kernel");
    [
      EnvVar::set("EUKHE_KERNEL_DIR", Some(kernel_dir.as_os_str())),
      EnvVar::set("EUKHE_OFFLINE", Some(std::ffi::OsStr::new("1"))),
      EnvVar::set("EUKHE_KERNEL_PYTHON", None),
    ]
  });
  let session = open_session(config, cx()).await.expect("open");
  session
    .root()
    .submit(InputSubmissionDraft::new("hi"), cx())
    .await
    .expect("submitted");
  session.root().wait_for_idle(cx()).await.expect("idle");
  session.close(cx()).await.expect("close");
  let (system, tools) = sent
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .take()
    .expect("the request was captured");
  assert_eq!(
    tools.iter().any(|tool| tool.name == "python"),
    kernel == Kernel::Available
  );
  let schemas: Vec<(String, usize)> = tools
    .iter()
    .map(|tool| {
      let bytes = serde_json::to_vec(tool).expect("a tool schema serializes");
      (tool.name.clone(), bytes.len())
    })
    .collect();
  let system = without_user_skills(&system);
  let total = system.len() + schemas.iter().map(|(_, bytes)| bytes).sum::<usize>();
  let report = format!(
    "system prompt {}, tool schemas {schemas:?}, total {total}",
    system.len()
  );
  (total, report)
}

fn without_user_skills(system: &str) -> String {
  let bundled = format!("{}/", get_bundled_skills_dir().display());
  let home = std::env::var_os("HOME").map(|home| home.to_string_lossy().into_owned());
  let mut skipping = false;
  let kept: Vec<&str> = system
    .split('\n')
    .filter(|line| {
      if line.starts_with('/') && line.ends_with("SKILL.md:") {
        skipping = home
          .as_deref()
          .is_some_and(|home| line.starts_with(home) && !line.starts_with(&bundled));
      } else if *line == "</skills>" {
        skipping = false;
      }
      !skipping
    })
    .collect();
  kept
    .join("\n")
    .replace("\n\n<skills>\n</skills>", "")
    .replace(&bundled, "skills/")
}
