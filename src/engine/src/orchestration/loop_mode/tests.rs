use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_tool_call, FauxAssistantMessageOptions, FauxResponseStep,
};
use eukhe_ai::providers::faux_script::{
  create_faux_script_models, parse_faux_script, FauxScriptProvider,
};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::entries::{UserData, USER_ENTRY};
use eukhe_durable::harness::types::{
  ConversationAbortOptions, InputSubmissionDraft, WhenBusy, WriteSubmissionDraft,
};
use eukhe_durable::harness::ConversationEntryQuery;
use eukhe_durable::types::EntryData;
use eukhe_types::budget::BudgetLimits;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::loop_mode::{
  LoopCheck, LoopCondition, LoopEnd, LoopEvidence, LoopLimit, LoopPhase, LoopState, LoopStatus,
  LoopVerdict,
};
use eukhe_types::pi_ai::{Message, StopReason, UserContent};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde_json::json;
use tokio::sync::watch;

use super::{
  hold_loop_for_compaction, interrupt_loop, loop_status, resume_loop_after_compaction,
  watch_loop_updates, LoopDoc, LOOP_MODE_DOC, LOOP_NOTICE_CUSTOM_TYPE,
};
use crate::orchestration::autonomous::{open_doc, read_doc, write_doc};
use crate::session::session_commands::{classify_session_command, execute_session_command};
use crate::session::{open_session, EukheSession, ModelRequest, SessionConfig, SessionStorage};
use crate::storage::entries::{custom_entry_draft, CUSTOM_ENTRY};

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

fn nth_run(n: u32) -> String {
  format!("r=$(cat runs 2>/dev/null || echo 0); r=$((r+1)); echo $r > runs; test $r -ge {n}")
}

fn answer(text: &str) -> FauxResponseStep {
  faux_assistant_message(text, FauxAssistantMessageOptions::default()).into()
}

fn failure() -> FauxResponseStep {
  faux_assistant_message(
    "",
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Error),
      error_message: Some("provider exploded".to_owned()),
      ..FauxAssistantMessageOptions::default()
    },
  )
  .into()
}

fn gated(text: &str) -> (FauxResponseStep, watch::Receiver<bool>, watch::Sender<bool>) {
  let (reached, reached_rx) = watch::channel(false);
  let (release, released) = watch::channel(false);
  let text = text.to_owned();
  let step = FauxResponseStep::Factory(Arc::new(move |_, options, _, _| {
    reached.send_replace(true);
    let signal = options.and_then(|options| options.stream.request.signal.clone());
    let mut released = released.clone();
    let text = text.clone();
    let pending: BoxFuture<'static, _> = async move {
      let open = async {
        if released.wait_for(|open| *open).await.is_err() {
          futures::future::pending::<()>().await;
        }
      };
      if let Some(signal) = signal {
        tokio::select! {
            () = open => Ok(faux_assistant_message(
                text.as_str(),
                FauxAssistantMessageOptions::default(),
            )),
            cancelled = signal.cancelled() => Err(cancelled),
        }
      } else {
        open.await;
        Ok(faux_assistant_message(
          text.as_str(),
          FauxAssistantMessageOptions::default(),
        ))
      }
    }
    .boxed();
    pending
  }));
  (step, reached_rx, release)
}

struct Lab {
  dir: tempfile::TempDir,
  session: EukheSession,
  provider: FauxScriptProvider,
}

fn project(dir: &Path) -> PathBuf {
  dir.join("project")
}

fn lab_config(
  dir: &Path,
  storage: SessionStorage,
  responses: Vec<FauxResponseStep>,
) -> (SessionConfig, FauxScriptProvider) {
  let agent_dir = dir.join("agent");
  let cwd = project(dir);
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::write(
    agent_dir.join("settings.json"),
    json!({ "retry": { "enabled": false } }).to_string(),
  )
  .expect("settings");
  let script = parse_faux_script(&json!({ "responses": [] }).to_string()).expect("the script");
  let (models, provider) = create_faux_script_models(script);
  provider.set_responses(responses);
  let mut config = SessionConfig::new(
    &agent_dir,
    &cwd,
    "0192a000-0000-7000-8000-0000000000d1",
    storage,
  );
  config.models = Some(models);
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: "faux-1".to_owned(),
  });
  (config, provider)
}

async fn open_in(
  dir: &Path,
  storage: SessionStorage,
  responses: Vec<FauxResponseStep>,
) -> (EukheSession, FauxScriptProvider) {
  let (config, provider) = lab_config(dir, storage, responses);
  let session = open_session(config, cx()).await.expect("the session opens");
  (session, provider)
}

async fn open(responses: Vec<FauxResponseStep>) -> Lab {
  let dir = tempfile::tempdir().expect("tempdir");
  let (session, provider) = open_in(dir.path(), SessionStorage::Memory, responses).await;
  Lab {
    dir,
    session,
    provider,
  }
}

impl Lab {
  async fn run(&self, text: &str) -> String {
    let command = classify_session_command(text).expect("a session command");
    let outcome =
      execute_session_command(&self.session, &self.session.main(), &command, cx()).await;
    if let Some(error) = outcome.error {
      return format!("Command failed: {error}");
    }
    self
      .rows(eukhe_types::slash_commands::SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE)
      .await
      .pop()
      .expect("a result row")
  }

  async fn idle(&self) {
    self
      .session
      .harness()
      .wait_for_idle(cx())
      .await
      .expect("idle");
  }

  async fn status(&self) -> LoopStatus {
    loop_status(self.session.harness(), self.session.main().id(), cx())
      .await
      .expect("the loop status")
  }

  async fn until(&self, ready: impl Fn(&LoopStatus) -> bool) -> LoopStatus {
    let mut updates = watch_loop_updates(self.session.harness(), self.session.main().id(), cx())
      .expect("the loop watch");
    loop {
      let status = updates.next().await.expect("a loop update");
      if ready(&status) {
        return status;
      }
    }
  }

  async fn sent(&self) -> Vec<(String, Option<u64>)> {
    self
      .sent_raw()
      .await
      .into_iter()
      .map(|(text, iteration)| (bare(&text).to_owned(), iteration))
      .collect()
  }

  async fn sent_raw(&self) -> Vec<(String, Option<u64>)> {
    let page = self
      .session
      .main()
      .entries(ConversationEntryQuery::default(), 1000, None, cx())
      .await
      .expect("entries");
    page
      .items
      .into_iter()
      .rev()
      .filter(|entry| entry.kind == USER_ENTRY.kind())
      .filter_map(|entry| {
        let origin = UserData::decode(entry.data.as_ref())
          .expect("origin")
          .origin;
        let iteration = match origin {
          InputOrigin::Loop { iteration } => Some(iteration),
          InputOrigin::User => None,
          other => panic!("an unexpected input: {other:?}"),
        };
        match entry.model.as_ref()?.first()? {
          Message::User(message) => match &message.content {
            UserContent::Text(text) => Some((text.clone(), iteration)),
            UserContent::Blocks(_) => None,
          },
          _ => None,
        }
      })
      .collect()
  }

  async fn rows(&self, custom_type: &str) -> Vec<String> {
    let page = self
      .session
      .main()
      .entries(ConversationEntryQuery::default(), 1000, None, cx())
      .await
      .expect("entries");
    page
      .items
      .into_iter()
      .rev()
      .filter_map(|entry| CUSTOM_ENTRY.narrow(entry).expect("narrow"))
      .map(|entry| entry.data().clone())
      .filter(|data| data.custom_type == custom_type)
      .filter_map(|data| match data.content {
        Some(UserContent::Text(text)) => Some(text),
        Some(UserContent::Blocks(_)) | None => None,
      })
      .collect()
  }

  async fn notices(&self) -> Vec<String> {
    self.rows(LOOP_NOTICE_CUSTOM_TYPE).await
  }

  async fn interrupt(&self) {
    let main = self.session.main();
    interrupt_loop(self.session.harness(), &main, cx())
      .await
      .expect("the interrupt");
    main
      .abort(ConversationAbortOptions::default(), cx())
      .await
      .expect("abort");
  }

  async fn write_loop(&self, doc: LoopDoc) {
    let main = self.session.main();
    let conversation_id = main.id();
    main
      .commit(
        move |tx| async move {
          let (draft, _) = open_doc(&tx, &LOOP_MODE_DOC, conversation_id).await?;
          write_doc(&draft, &doc)?;
          Ok(())
        },
        cx(),
      )
      .await
      .expect("the loop document");
  }

  async fn close(self) {
    self.session.close(cx()).await.expect("close");
  }
}

fn sends(text: &str, iterations: &[u64]) -> Vec<(String, Option<u64>)> {
  iterations
    .iter()
    .map(|iteration| (text.to_owned(), Some(*iteration)))
    .collect()
}

fn bare(text: &str) -> &str {
  match text.split_once("\n[/loop]\n") {
    Some((_, prompt)) => prompt,
    None => text,
  }
}

fn loop_in_turn(iteration: u64, remaining: Option<u64>) -> LoopDoc {
  LoopDoc {
    state: LoopState {
      phase: LoopPhase::Turn,
      iteration,
      remaining,
      prompt: "go".to_owned(),
      ..LoopState::default()
    },
    loop_id: Some("t".to_owned()),
    ..LoopDoc::default()
  }
}

#[allow(clippy::unnecessary_wraps)]
fn until(command: &str) -> Option<LoopCondition> {
  Some(LoopCondition {
    command: command.to_owned(),
    until: true,
    stated: false,
  })
}

const OWNERS_CONDITION: &str = "you should definitely be iterating on that skill until it works reliably. you should and could test this out on the https://github.com/gildrb/dotfiles repository.";

#[tokio::test]
async fn a_condition_in_words_is_decided_by_a_model_judge() {
  let lab = open(vec![
    answer("one"),
    answer("FAIL\nThe diff shows no change to the skill."),
    answer("two"),
    answer("PASS\nThe diff and the answer show the skill tested."),
    answer("no"),
  ])
  .await;
  let shown = lab.run(&format!("/loop --until {OWNERS_CONDITION}")).await;
  assert!(
        shown.starts_with(
            "Loop on: repeats after each turn until a model judge finds this met: \"you should definitely be iterating"
        ) && shown.ends_with("\". Esc suspends the ongoing loop; /loop again to disable."),
        "{shown}"
    );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends(OWNERS_CONDITION, &[1, 2]));
  assert_eq!(
        lab.notices().await,
        vec![
            "Loop done: a model judge found the condition met (The diff and the answer show the skill tested.)."
                .to_owned()
        ]
    );
  let status = lab.status().await;
  assert_eq!(
    (
      status.state.condition,
      status.state.last_check,
      status.verdict
    ),
    (
      Some(LoopCondition {
        command: OWNERS_CONDITION.to_owned(),
        until: true,
        stated: true,
      }),
      Some(LoopCheck {
        iteration: 2,
        evidence: LoopEvidence::Ruled { met: true },
      }),
      Some(LoopVerdict::Confirmed),
    )
  );
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_judge_that_cannot_decide_ends_the_loop() {
  let lab = open(vec![answer("one"), answer("Maybe."), answer("no")]).await;
  lab
    .run("/loop 5 --until the README explains every flag")
    .await;
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    sends("the README explains every flag", &[1])
  );
  assert_eq!(
        lab.notices().await,
        vec![
            "Loop stopped: the judge could not decide (its reply starts with neither PASS nor FAIL: Maybe.)."
                .to_owned()
        ]
    );
  let status = lab.status().await;
  assert_eq!(
    (status.state.phase, status.verdict),
    (
      LoopPhase::Ended {
        end: LoopEnd::CheckBroke
      },
      Some(LoopVerdict::Broken)
    )
  );
  lab.close().await;
}

async fn start_build(lab: &Lab, command: &str) -> PathBuf {
  let cwd = project(lab.dir.path());
  let prompt = format!("/loop --until \"touch started; {command}\" build");
  lab.run(&prompt).await;
  tokio::time::timeout(std::time::Duration::from_secs(5), async {
    let started = cwd.join("started");
    while !started.exists() {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("check started");
  cwd
}

#[tokio::test]
async fn stopping_a_running_check_releases_the_turn_without_a_verdict() {
  let lab = open(vec![answer("one")]).await;
  start_build(&lab, "sleep 600").await;
  lab.run("/loop --stop").await;
  tokio::time::timeout(std::time::Duration::from_secs(5), lab.idle())
    .await
    .expect("stopped the check");
  let status = lab.status().await;
  assert!(!status.state.phase.is_on());
  assert_eq!(status.state.last_check, None);
  lab.close().await;
}

#[tokio::test]
async fn a_verbose_build_can_finish_after_more_than_an_hour() {
  let lab = open(vec![answer("one")]).await;
  let check = "while ! test -f release; do sleep 0.01; done; \
               printf '%2097152s' x; printf '%2097152s' y >&2";
  let cwd = start_build(&lab, check).await;
  tokio::time::pause();
  tokio::time::advance(std::time::Duration::from_secs(7_200)).await;
  tokio::time::resume();
  std::fs::write(cwd.join("release"), "").expect("release build");
  tokio::time::timeout(std::time::Duration::from_secs(5), lab.idle())
    .await
    .expect("both pipes drained");
  assert_eq!(
    lab.status().await.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::Satisfied
    }
  );
  lab.close().await;
}

#[tokio::test]
async fn an_explicit_check_timeout_breaks_the_loop_without_repeating() {
  let lab = open(vec![answer("one"), answer("unused")]).await;
  std::fs::write(
    lab.dir.path().join("agent/settings.json"),
    json!({ "loop": { "conditionTimeoutMs": 150 } }).to_string(),
  )
  .expect("set timeout");
  lab.run("/loop --while 'sleep 600' build").await;
  tokio::time::timeout(std::time::Duration::from_secs(5), lab.idle())
    .await
    .expect("configured timeout");
  let status = lab.status().await;
  assert_eq!(
    status.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::CheckBroke
    }
  );
  assert_eq!(
    status.state.last_check.map(|check| check.evidence),
    Some(LoopEvidence::TimedOut)
  );
  assert_eq!(lab.sent().await, sends("build", &[1]));
  lab.close().await;
}

#[tokio::test]
async fn closing_during_a_failed_turn_check_leaves_it_for_restart() {
  let lab = open(vec![failure()]).await;
  start_build(&lab, "sleep 600").await;
  assert_eq!(lab.status().await.state.phase, LoopPhase::Judging);
  tokio::time::timeout(std::time::Duration::from_secs(5), lab.close())
    .await
    .expect("closing cancels the running check");
}

#[tokio::test]
async fn a_loop_repeats_until_its_condition_command_succeeds() {
  let lab = open(vec![
    answer("one"),
    answer("two"),
    answer("three"),
    answer("no"),
  ])
  .await;
  let check = nth_run(3);
  let shown = lab.run(&format!("/loop 10 --until '{check}' fix it")).await;
  assert!(
        shown.starts_with("Loop mode enabled. Limited to 10 repeats after the first turn (11 turns at most). 10 of 10 repeats remaining. Continuing until `"),
        "{shown}"
    );
  assert!(
    shown.ends_with(
      " Repeating it after each turn. Esc suspends the ongoing loop; /loop again to disable."
    ),
    "{shown}"
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("fix it", &[1, 2, 3]));
  let notices = lab.notices().await;
  assert_eq!(notices.len(), 1, "{notices:?}");
  assert!(
    notices[0].starts_with("Loop condition `")
      && notices[0].ends_with("` is now satisfied. Loop mode disabled."),
    "{notices:?}"
  );
  let status = lab.status().await;
  assert_eq!(
    (status.state, status.verdict, status.limit),
    (
      LoopState {
        phase: LoopPhase::Ended {
          end: LoopEnd::Satisfied
        },
        iteration: 3,
        remaining: Some(8),
        deadline_ms: None,
        condition: until(&check),
        prompt: "fix it".to_owned(),
        failures: 0,
        last_check: Some(LoopCheck {
          iteration: 3,
          evidence: LoopEvidence::Exited { code: 0 },
        }),
      },
      Some(LoopVerdict::Confirmed),
      Some(LoopLimit::Iterations { iterations: 10 }),
    )
  );
  assert_eq!(
    std::fs::read_to_string(project(lab.dir.path()).join("runs"))
      .expect("runs")
      .trim(),
    "3"
  );
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_count_bounds_the_automatic_iterations() {
  let lab = open(vec![answer("1"), answer("2"), answer("3"), answer("no")]).await;
  lab.run("/loop 2 go").await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2, 3]));
  assert_eq!(
    lab.notices().await,
    vec!["Loop limit reached. Loop mode disabled.".to_owned()]
  );
  let status = lab.status().await;
  assert_eq!(
    (status.state.phase, status.state.remaining, status.verdict),
    (
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns
      },
      Some(0),
      None
    )
  );
  lab.close().await;
}

#[tokio::test]
async fn a_loop_stops_when_the_budget_funds_no_further_turn() {
  let lab = open(vec![
    answer("1"),
    answer("2"),
    answer("3"),
    answer("4"),
    answer("no"),
  ])
  .await;
  lab
    .session
    .budget()
    .set_standing(BudgetLimits {
      requests: Some(3),
      ..BudgetLimits::default()
    })
    .expect("the budget is set");
  lab.run("/loop 10 go").await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  assert_eq!(
    lab.notices().await,
    vec!["Loop stopped: the budget funds no further turn.".to_owned()]
  );
  let status = lab.status().await;
  assert_eq!(
    status.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfBudget
    }
  );
  assert_eq!(lab.provider.get_pending_response_count(), 3);
  lab.close().await;
}

#[tokio::test]
async fn a_loop_stops_when_the_budget_has_no_tool_call_left() {
  let lab = open(vec![
    faux_assistant_message(
      faux_tool_call(
        "read",
        json!({ "i": "Reading notes", "path": "notes.txt" })
          .as_object()
          .cloned()
          .expect("an object"),
        Some("call-read".to_owned()),
      ),
      FauxAssistantMessageOptions {
        stop_reason: Some(StopReason::ToolUse),
        ..FauxAssistantMessageOptions::default()
      },
    )
    .into(),
    answer("1"),
    answer("2"),
    answer("3"),
    answer("no"),
  ])
  .await;
  std::fs::write(project(lab.dir.path()).join("notes.txt"), "alpha\n").expect("notes");
  lab
    .session
    .budget()
    .set_standing(BudgetLimits {
      tool_calls: Some(1),
      ..BudgetLimits::default()
    })
    .expect("the budget is set");
  lab.run("/loop 10 go").await;
  lab.idle().await;
  assert_eq!(
    (
      lab.sent().await,
      lab.notices().await,
      lab.status().await.state.phase,
      lab
        .session
        .budget()
        .report()
        .map(|report| report.spent.tool_calls),
      lab.provider.get_pending_response_count()
    ),
    (
      sends("go", &[1]),
      vec!["Loop stopped: the budget funds no further turn.".to_owned()],
      LoopPhase::Ended {
        end: LoopEnd::OutOfBudget
      },
      Some(1),
      3
    )
  );
  lab.close().await;
}

#[tokio::test]
async fn an_armed_loop_repeats_the_next_prompt_of_the_user() {
  let lab = open(vec![answer("1"), answer("2"), answer("no")]).await;
  let shown = lab.run("/loop 1").await;
  assert_eq!(
        shown,
        "Loop mode enabled. Limited to 1 repeat after the first turn (2 turns at most). 1 of 1 repeat remaining. Your next prompt will repeat after each turn. Esc suspends the ongoing loop; /loop again to disable."
    );
  assert_eq!(lab.status().await.state.phase, LoopPhase::Armed);
  lab
    .session
    .main()
    .submit(InputSubmissionDraft::new("polish it"), cx())
    .await
    .expect("submit");
  let ended = lab
    .until(|status| matches!(status.state.phase, LoopPhase::Ended { .. }))
    .await;
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    vec![
      ("polish it".to_owned(), None),
      ("polish it".to_owned(), Some(2))
    ]
  );
  assert_eq!(
    ended.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfTurns
    }
  );
  lab.close().await;
}

#[tokio::test]
async fn an_armed_loop_uses_admission_order_not_the_clock() {
  let (first, mut reached, release) = gated("one");
  let dir = tempfile::tempdir().expect("tempdir");
  let (mut config, provider) = lab_config(
    dir.path(),
    SessionStorage::Memory,
    vec![
      first,
      answer("two"),
      answer("no"),
      answer("three"),
      answer("four"),
      answer("no"),
    ],
  );
  config.now = Some(Arc::new(|| 1.0));
  let lab = Lab {
    dir,
    session: open_session(config, cx()).await.expect("the session opens"),
    provider,
  };
  let main = lab.session.main();
  main
    .submit(InputSubmissionDraft::new("earlier"), cx())
    .await
    .expect("submit");
  reached.wait_for(|reached| *reached).await.expect("running");
  main
    .submit(InputSubmissionDraft::new("queued"), cx())
    .await
    .expect("queued");
  lab.run("/loop 1").await;
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(lab.status().await.state.phase, LoopPhase::Armed);
  main
    .submit(InputSubmissionDraft::new("next"), cx())
    .await
    .expect("submit");
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    vec![
      ("earlier".to_owned(), None),
      ("queued".to_owned(), None),
      ("next".to_owned(), None),
      ("next".to_owned(), Some(2)),
    ]
  );
  lab.close().await;
}

#[tokio::test]
async fn a_broken_condition_ends_the_loop() {
  let lab = open(vec![answer("1"), answer("no")]).await;
  lab.run("/loop --until 'echo boom; exit 127' go").await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1]));
  assert_eq!(
        lab.notices().await,
        vec![
            "Loop stopped: the condition command `echo boom; exit 127` could not run (exit 127: command not found)."
                .to_owned()
        ]
    );
  let status = lab.status().await;
  assert_eq!(
    (status.state.phase, status.verdict),
    (
      LoopPhase::Ended {
        end: LoopEnd::CheckBroke
      },
      Some(LoopVerdict::Broken)
    )
  );
  lab.close().await;
}

#[tokio::test]
async fn a_failing_condition_is_not_yet() {
  let lab = open(vec![answer("1"), answer("2"), answer("no")]).await;
  let check =
    "r=$(cat runs 2>/dev/null || echo 0); r=$((r+1)); echo $r > runs; test $r -ge 2 || exit 3";
  lab.run(&format!("/loop --until '{check}' go")).await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  let notices = lab.notices().await;
  assert!(
    notices.len() == 1 && notices[0].ends_with("` is now satisfied. Loop mode disabled."),
    "{notices:?}"
  );
  lab.close().await;
}

#[tokio::test]
async fn a_while_loop_stops_once_its_command_fails() {
  let lab = open(vec![answer("1"), answer("2"), answer("no")]).await;
  let check = "r=$(cat runs 2>/dev/null || echo 0); r=$((r+1)); echo $r > runs; test $r -lt 2";
  lab.run(&format!("/loop --while '{check}' go")).await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  let notices = lab.notices().await;
  assert!(
    notices.len() == 1 && notices[0].ends_with("` no longer holds. Loop mode disabled."),
    "{notices:?}"
  );
  lab.close().await;
}

#[tokio::test]
async fn loop_again_ends_the_loop_once() {
  let (first, mut reached, release) = gated("1");
  let lab = open(vec![first, answer("no")]).await;
  lab.run("/loop go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  assert_eq!(lab.run("/loop 5 other").await, "Loop mode disabled.");
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1]));
  assert_eq!(
    lab.status().await.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::Stopped
    }
  );
  assert_eq!(lab.run("/loop --stop").await, "Loop mode is not enabled.");
  assert_eq!(lab.notices().await, Vec::<String>::new());
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn the_users_interrupt_in_a_turn_pauses_the_loop_until_the_user_prompts() {
  let (stuck, mut reached, _release) = gated("never");
  let lab = open(vec![stuck, answer("a"), answer("b"), answer("no")]).await;
  lab.run("/loop 1 go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  lab.interrupt().await;
  let paused = lab
    .until(|status| status.state.phase == LoopPhase::Paused)
    .await;
  assert_eq!(
    (paused.state.prompt.as_str(), paused.state.remaining),
    ("", Some(1))
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1]));
  lab
    .session
    .main()
    .submit(InputSubmissionDraft::new("new plan"), cx())
    .await
    .expect("submit");
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    vec![
      ("go".to_owned(), Some(1)),
      ("new plan".to_owned(), None),
      ("new plan".to_owned(), Some(3)),
    ]
  );
  assert_eq!(
    lab.notices().await,
    vec!["Loop limit reached. Loop mode disabled.".to_owned()]
  );
  lab.close().await;
}

#[tokio::test]
async fn the_users_interrupt_in_the_check_pauses_the_loop() {
  let lab = open(vec![answer("1"), answer("no")]).await;
  lab.run("/loop --until 'sleep 20' go").await;
  lab
    .until(|status| status.state.phase == LoopPhase::Judging)
    .await;
  lab.interrupt().await;
  lab
    .until(|status| status.state.phase == LoopPhase::Paused)
    .await;
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn an_abort_that_is_not_the_users_is_a_failed_turn() {
  let (stuck, mut reached, _release) = gated("never");
  let lab = open(vec![stuck, answer("two"), answer("no")]).await;
  lab.run("/loop 1 go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  lab
    .session
    .main()
    .abort(ConversationAbortOptions::default(), cx())
    .await
    .expect("abort");
  let settled = lab
    .until(|status| {
      matches!(
        status.state.phase,
        LoopPhase::Paused | LoopPhase::Ended { .. }
      )
    })
    .await;
  assert_eq!(
    settled.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfTurns
    }
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_turn_a_close_cut_is_taken_up_as_a_failed_turn() {
  let dir = tempfile::tempdir().expect("tempdir");
  let storage = || SessionStorage::Jsonl {
    dir: dir.path().join("session"),
    fsync: true,
  };
  let (stuck, mut reached, _release) = gated("never");
  let (session, provider) = open_in(dir.path(), storage(), vec![stuck]).await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  lab.run("/loop 1 go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  lab.session.deps().begin_close().await;
  lab
    .session
    .main()
    .abort(ConversationAbortOptions::default(), cx())
    .await
    .expect("abort");
  lab.session.close(cx()).await.expect("close");

  let (session, provider) = open_in(dir.path(), storage(), vec![answer("two"), answer("no")]).await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  let settled = lab
    .until(|status| {
      matches!(
        status.state.phase,
        LoopPhase::Paused | LoopPhase::Ended { .. }
      )
    })
    .await;
  assert_eq!(
    settled.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfTurns
    }
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_restart_takes_up_a_turn_that_ran_and_goes_on() {
  let dir = tempfile::tempdir().expect("tempdir");
  let storage = || SessionStorage::Jsonl {
    dir: dir.path().join("session"),
    fsync: true,
  };
  let (session, provider) = open_in(dir.path(), storage(), vec![answer("one")]).await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  lab
    .session
    .main()
    .submit(
      InputSubmissionDraft {
        request_id: Some("loop:t:1".to_owned()),
        content: UserContent::Text("go".to_owned()),
        when_busy: Some(WhenBusy::FollowUp),
        origin: InputOrigin::Loop { iteration: 1 },
        entry: None,
      },
      cx(),
    )
    .await
    .expect("iteration 1");
  lab.idle().await;
  lab.write_loop(loop_in_turn(1, Some(2))).await;
  lab.session.close(cx()).await.expect("close");

  let (session, provider) = open_in(
    dir.path(),
    storage(),
    vec![answer("two"), answer("three"), answer("no")],
  )
  .await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  let settled = lab
    .until(|status| {
      matches!(
        status.state.phase,
        LoopPhase::Paused | LoopPhase::Ended { .. }
      )
    })
    .await;
  assert_eq!(
    (settled.state.phase, settled.state.iteration),
    (
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns
      },
      3
    )
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2, 3]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_refused_submission_is_a_failed_turn() {
  let lab = open(vec![answer("three"), answer("no")]).await;
  for request_id in ["loop:t:1:1", "loop:t:2:1"] {
    let entry = custom_entry_draft(
      "taken",
      UserContent::Text("taken".to_owned()),
      true,
      None,
      0,
    )
    .expect("an entry");
    lab
      .session
      .main()
      .submit(
        WriteSubmissionDraft {
          request_id: Some(request_id.to_owned()),
          entry,
        },
        cx(),
      )
      .await
      .expect("the write");
  }
  lab
    .write_loop(LoopDoc {
      held: true,
      ..loop_in_turn(1, Some(2))
    })
    .await;
  let main = lab.session.main();
  resume_loop_after_compaction(lab.session.deps(), &main, cx())
    .await
    .expect("resume");
  let settled = lab
    .until(|status| {
      matches!(
        status.state.phase,
        LoopPhase::Paused | LoopPhase::Ended { .. }
      )
    })
    .await;
  assert_eq!(
    (settled.state.phase, settled.state.iteration),
    (
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns
      },
      3
    )
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[3]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn three_failed_turns_in_a_row_end_the_loop() {
  let lab = open(vec![failure(), failure(), failure(), answer("no")]).await;
  lab.run("/loop go").await;
  let ended = lab
    .until(|status| matches!(status.state.phase, LoopPhase::Ended { .. }))
    .await;
  assert_eq!(
    (
      ended.state.phase,
      ended.state.failures,
      ended.state.iteration
    ),
    (
      LoopPhase::Ended {
        end: LoopEnd::TurnsFailed
      },
      3,
      3
    )
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2, 3]));
  assert_eq!(
    lab.notices().await,
    vec!["Loop stopped: 3 turns failed in a row.".to_owned()]
  );
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_duration_past_the_wire_keeps_the_loop_going() {
  let lab = open(vec![
    answer("1"),
    answer("2"),
    failure(),
    failure(),
    failure(),
    answer("no"),
  ])
  .await;
  lab.run("/loop 27777777h go").await;
  let ended = lab
    .until(|status| matches!(status.state.phase, LoopPhase::Ended { .. }))
    .await;
  assert_eq!(
    (
      ended.state.phase,
      ended.state.iteration,
      ended.state.deadline_ms
    ),
    (
      LoopPhase::Ended {
        end: LoopEnd::TurnsFailed
      },
      5,
      None
    )
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2, 3, 4, 5]));
  lab.close().await;
}

#[test]
fn stop_does_not_wait_for_funding() {
  tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .max_blocking_threads(1)
    .build()
    .expect("runtime")
    .block_on(async {
      let lab = open(vec![]).await;
      lab.run("/loop 1").await;
      let (release, released) = std::sync::mpsc::channel::<()>();
      let worker = tokio::task::spawn_blocking(move || released.recv());
      let main = lab.session.main();
      let stopped = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        super::execute_loop_command(lab.session.deps(), &main, "--stop", cx()),
      )
      .await;
      drop(release);
      let _ = worker.await.expect("worker");
      stopped
        .expect("stop does not need the ledger")
        .expect("stop");
      assert!(!lab.status().await.state.phase.is_on());
      lab.close().await;
    });
}

async fn settle_during_funding(
  lab: &Lab,
  action: impl std::future::Future<Output = ()>,
) -> Option<(String, InputOrigin)> {
  use super::drive::{Input, Mode, Turn};
  use eukhe_bend::rules::loop_mode::TurnOutcome;
  use eukhe_durable::harness::LIVE_DOC;

  let main = lab.session.main();
  let run = read_doc(lab.session.harness(), &LIVE_DOC, main.id(), cx())
    .await
    .expect("read live")
    .and_then(|live| live.run)
    .expect("running");
  let mut host = super::host_of(lab.session.deps());
  let reached = Arc::new(tokio::sync::Notify::new());
  let started = Arc::clone(&reached);
  let (release, released) = tokio::sync::watch::channel(false);
  host.funded = Arc::new(move || {
    started.notify_one();
    futures::executor::block_on(released.clone().wait_for(|ready| *ready)).is_ok()
  });
  let doc = read_doc(lab.session.harness(), &LOOP_MODE_DOC, main.id(), cx())
    .await
    .expect("read loop")
    .expect("pending");
  let settle = host.drive(
    &main,
    Input::TurnSettled(Turn::from(&doc), TurnOutcome::Ran),
    Mode::Yield(run.task_id),
    None,
    cx(),
  );
  let (result, ()) = tokio::join!(settle, async {
    reached.notified().await;
    action.await;
    release.send_replace(true);
  });
  result.expect("settlement")
}

#[tokio::test]
async fn uninterrupted_funding_and_replayed_yield_advance_once() {
  let (first, mut reached, release) = gated("one");
  let lab = open(vec![first, answer("two")]).await;
  lab.run("/loop 1 go").await;
  reached.wait_for(|ready| *ready).await.expect("first turn");
  let (_, origin) = settle_during_funding(&lab, async {})
    .await
    .expect("continuation");
  assert_eq!(origin, InputOrigin::Loop { iteration: 2 });
  assert_eq!(lab.status().await.state.iteration, 2);
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 2]));
  assert_eq!(
    lab.status().await.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfTurns
    }
  );
  lab.close().await;
}

#[tokio::test]
async fn queued_input_after_yield_resumes_unplaced_iteration_once() {
  for when_busy in [WhenBusy::FollowUp, WhenBusy::Steer] {
    let (first, mut reached, release) = gated("one");
    let lab = open(vec![first, answer("side answer"), answer("two")]).await;
    lab.run("/loop 1 go").await;
    reached.wait_for(|ready| *ready).await.expect("first turn");
    let (_, origin) = settle_during_funding(&lab, async {}).await.expect("yield");
    assert_eq!(origin, InputOrigin::Loop { iteration: 2 });
    assert_eq!(lab.sent().await, sends("go", &[1]));
    let mut question = InputSubmissionDraft::new(UserContent::Text("question".to_owned()));
    question.when_busy = Some(when_busy);
    lab
      .session
      .main()
      .submit(question, cx())
      .await
      .expect("queued");
    release.send_replace(true);
    lab.idle().await;
    assert_eq!(
      lab.sent().await,
      vec![
        ("go".to_owned(), Some(1)),
        ("question".to_owned(), None),
        ("go".to_owned(), Some(2)),
      ]
    );
    assert_eq!(
      lab.status().await.state.phase,
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns
      }
    );
    lab.close().await;
  }
}

#[tokio::test]
async fn cancelled_yield_resumes_unplaced_iteration_unless_interrupted() {
  for interrupt in [false, true] {
    let (first, mut reached, _release) = gated("one");
    let lab = open(vec![first, answer("two")]).await;
    lab.run("/loop 1 go").await;
    reached.wait_for(|ready| *ready).await.expect("first turn");
    let (_, origin) = settle_during_funding(&lab, async {}).await.expect("yield");
    assert_eq!(origin, InputOrigin::Loop { iteration: 2 });
    if interrupt {
      lab.interrupt().await;
      lab.idle().await;
      assert_eq!(lab.status().await.state.phase, LoopPhase::Paused);
      assert_eq!(lab.sent().await, sends("go", &[1]));
    } else {
      lab
        .session
        .main()
        .abort(ConversationAbortOptions::default(), cx())
        .await
        .expect("cancel generation");
      lab
        .until(|status| matches!(status.state.phase, LoopPhase::Ended { .. }))
        .await;
      lab.idle().await;
      assert_eq!(lab.sent().await, sends("go", &[1, 2]));
    }
    lab.close().await;
  }
}

#[tokio::test]
async fn queued_input_during_funding_defers_and_resumes_once() {
  for when_busy in [WhenBusy::FollowUp, WhenBusy::Steer] {
    let (first, mut reached, release) = gated("one");
    let lab = open(vec![first, answer("side answer"), answer("two")]).await;
    lab.run("/loop 1 go").await;
    reached.wait_for(|ready| *ready).await.expect("first turn");
    let initial = lab.status().await;
    let next = settle_during_funding(&lab, async {
      lab
        .session
        .main()
        .submit(
          InputSubmissionDraft {
            request_id: None,
            content: UserContent::Text("question".to_owned()),
            when_busy: Some(when_busy),
            origin: InputOrigin::User,
            entry: None,
          },
          cx(),
        )
        .await
        .expect("queued");
    })
    .await;
    assert_eq!(lab.status().await.state, initial.state);
    assert_eq!(next, None);
    release.send_replace(true);
    lab.idle().await;
    assert_eq!(
      lab.sent().await,
      vec![
        ("go".to_owned(), Some(1)),
        ("question".to_owned(), None),
        ("go".to_owned(), Some(2)),
      ]
    );
    assert_eq!(
      lab.status().await.state.phase,
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns
      }
    );
    lab.close().await;
  }
}

#[tokio::test]
async fn queued_input_before_launch_preserves_iteration() {
  let (user, mut reached, release) = gated("side answer");
  let lab = open(vec![user, answer("one"), answer("two")]).await;
  let main = lab.session.main();
  main
    .submit(
      InputSubmissionDraft::new(UserContent::Text("question".to_owned())),
      cx(),
    )
    .await
    .expect("human input");
  reached.wait_for(|ready| *ready).await.expect("human turn");
  let doc = loop_in_turn(1, Some(1));
  lab.write_loop(doc.clone()).await;
  let host = super::host_of(lab.session.deps());
  host
    .start(&main, &doc, 1, "go".to_owned(), cx())
    .await
    .expect("launch");
  let inbox = read_doc(
    lab.session.harness(),
    &eukhe_durable::harness::INBOX_DOC,
    main.id(),
    cx(),
  )
  .await
  .expect("read inbox")
  .unwrap_or_default();
  assert_eq!(inbox.items, Vec::new());
  assert_eq!(lab.status().await.state, doc.state);
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    vec![
      ("question".to_owned(), None),
      ("go".to_owned(), Some(1)),
      ("go".to_owned(), Some(2)),
    ]
  );
  lab.close().await;
}

#[tokio::test]
async fn stale_settlement_cannot_advance_replacement() {
  let (first, mut reached, release) = gated("one");
  let lab = open(vec![first, answer("new")]).await;
  lab.run("/loop 1 go").await;
  reached.wait_for(|ready| *ready).await.expect("first turn");
  let replacement = loop_in_turn(1, Some(1));
  let next = settle_during_funding(&lab, async {
    lab.run("/loop --stop").await;
    lab.write_loop(replacement.clone()).await;
  })
  .await;
  assert_eq!(lab.status().await.state, replacement.state);
  assert_eq!(next, None);
  lab.run("/loop --stop").await;
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1]));
  lab.close().await;
}

#[tokio::test]
async fn stop_or_abort_during_funding_prevents_launch() {
  for abort in [false, true] {
    let (first, mut reached, release) = gated("one");
    let lab = open(vec![first, answer("unused")]).await;
    lab.run("/loop 1 --until 'true' go").await;
    reached.wait_for(|ready| *ready).await.expect("first turn");
    let next = settle_during_funding(&lab, async {
      if abort {
        lab.interrupt().await;
      } else {
        lab.run("/loop --stop").await;
      }
    })
    .await;
    assert_eq!(next, None);
    release.send_replace(true);
    lab.idle().await;
    let status = lab.status().await;
    assert_eq!(status.verdict, None);
    assert_eq!(status.state.phase == LoopPhase::Paused, abort);
    assert_eq!(lab.sent().await, sends("go", &[1]));
    lab.close().await;
  }
}

#[tokio::test]
async fn a_queued_user_message_runs_before_the_next_iteration() {
  let (first, mut reached, release) = gated("1");
  let lab = open(vec![
    first,
    answer("2"),
    answer("3"),
    answer("4"),
    answer("no"),
  ])
  .await;
  lab.run("/loop 2 go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  lab
    .session
    .main()
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text("also this".to_owned()),
        when_busy: Some(WhenBusy::FollowUp),
        origin: InputOrigin::User,
        entry: None,
      },
      cx(),
    )
    .await
    .expect("queued");
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(
    lab.sent().await,
    vec![
      ("go".to_owned(), Some(1)),
      ("also this".to_owned(), None),
      ("go".to_owned(), Some(2)),
      ("go".to_owned(), Some(3)),
    ]
  );
  assert_eq!(
    lab.status().await.state.phase,
    LoopPhase::Ended {
      end: LoopEnd::OutOfTurns
    }
  );
  lab.close().await;
}

#[tokio::test]
async fn a_deferred_check_waits_for_the_queue_to_drain_before_running_again() {
  let (notice, mut reached, release) = gated("notice handled");
  let lab = open(vec![answer("one"), notice, answer("follow-up handled")]).await;
  let cwd = start_build(
    &lab,
    "echo run >> checks; while ! test -f release; do sleep 0.01; done; echo checked",
  )
  .await;
  let main = lab.session.main();
  let follow_up = |text: &str, origin| InputSubmissionDraft {
    request_id: None,
    content: UserContent::Text(text.to_owned()),
    when_busy: Some(WhenBusy::FollowUp),
    origin,
    entry: None,
  };
  let notice = InputOrigin::Report {
    report: eukhe_types::input_origin::Report::BashDone {
      pid: 1,
      exit_code: 0,
      stopped_by: None,
    },
  };
  main
    .submit(follow_up("job finished", notice), cx())
    .await
    .expect("queue notice during check");
  std::fs::write(cwd.join("release"), "").expect("release check");
  reached.wait_for(|ready| *ready).await.expect("notice runs");
  let doc = read_doc(lab.session.harness(), &LOOP_MODE_DOC, main.id(), cx())
    .await
    .expect("read loop")
    .expect("pending loop");
  assert_eq!(doc.state.phase, LoopPhase::Judging);
  assert_eq!(doc.check_output, None);
  main
    .submit(follow_up("also this", InputOrigin::User), cx())
    .await
    .expect("queue follow-up during notice");
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(
    std::fs::read_to_string(cwd.join("checks")).expect("checks"),
    "run\nrun\n"
  );
  let status = lab.status().await;
  assert_eq!(status.state.iteration, 1);
  assert_eq!(status.verdict, Some(LoopVerdict::Confirmed));
  lab.close().await;
}

#[tokio::test]
async fn a_loop_resumes_at_the_same_iteration_after_a_crash() {
  let dir = tempfile::tempdir().expect("tempdir");
  let storage = || SessionStorage::Jsonl {
    dir: dir.path().join("session"),
    fsync: true,
  };
  let check = nth_run(3);
  let (stuck, mut reached, _release) = gated("never");
  let (session, provider) = open_in(dir.path(), storage(), vec![answer("one"), stuck]).await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  lab.run(&format!("/loop 10 --until '{check}' fix it")).await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("iteration 2 runs");
  let before = lab.status().await;
  assert_eq!(
    (before.state.phase, before.state.iteration, before.verdict),
    (LoopPhase::Turn, 2, Some(LoopVerdict::Refuted))
  );
  assert_eq!(lab.sent().await, sends("fix it", &[1, 2]));
  lab.session.close(cx()).await.expect("close");

  let (session, provider) = open_in(
    dir.path(),
    storage(),
    vec![answer("two"), answer("three"), answer("no")],
  )
  .await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  assert_eq!(lab.status().await, before);
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("fix it", &[1, 2, 3]));
  let status = lab.status().await;
  assert_eq!(
    (
      status.state.phase,
      status.state.iteration,
      status.state.condition,
      status.state.remaining
    ),
    (
      LoopPhase::Ended {
        end: LoopEnd::Satisfied
      },
      3,
      until(&check),
      Some(8)
    )
  );
  assert_eq!(lab.notices().await.len(), 1);
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn a_crash_in_the_check_runs_the_check_again() {
  let dir = tempfile::tempdir().expect("tempdir");
  let storage = || SessionStorage::Jsonl {
    dir: dir.path().join("session"),
    fsync: true,
  };
  let check = "while [ ! -f go ]; do sleep 0.05; done";
  let (session, provider) = open_in(dir.path(), storage(), vec![answer("one")]).await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  lab.run(&format!("/loop --until '{check}' fix it")).await;
  let before = lab
    .until(|status| status.state.phase == LoopPhase::Judging)
    .await;
  lab.session.close(cx()).await.expect("close");

  std::fs::write(project(dir.path()).join("go"), "").expect("go");
  let (session, provider) = open_in(
    dir.path(),
    storage(),
    vec![answer("one again"), answer("no")],
  )
  .await;
  let lab = Lab {
    dir: tempfile::tempdir().expect("tempdir"),
    session,
    provider,
  };
  assert_eq!(lab.status().await.state, before.state);
  let ended = lab
    .until(|status| matches!(status.state.phase, LoopPhase::Ended { .. }))
    .await;
  assert_eq!(
    (ended.state.phase, ended.state.iteration),
    (
      LoopPhase::Ended {
        end: LoopEnd::Satisfied
      },
      1
    )
  );
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("fix it", &[1]));
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}

#[tokio::test]
async fn the_status_says_why_the_loop_still_runs() {
  let (stuck, mut reached, release) = gated("2");
  let lab = open(vec![answer("1"), stuck, answer("no")]).await;
  lab.run("/loop 5 --until 'test -f done' fix it").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("iteration 2 runs");
  let status = lab.status().await;
  assert_eq!(
    (status.state.clone(), status.verdict),
    (
      LoopState {
        phase: LoopPhase::Turn,
        iteration: 2,
        remaining: Some(4),
        deadline_ms: None,
        condition: until("test -f done"),
        prompt: "fix it".to_owned(),
        failures: 0,
        last_check: Some(LoopCheck {
          iteration: 1,
          evidence: LoopEvidence::Exited { code: 1 },
        }),
      },
      Some(LoopVerdict::Refuted)
    )
  );
  assert_eq!(
        lab.run("/loop --status").await,
        "Loop: running iteration 2, 4 of 5 repeats remaining, until `test -f done` succeeds, last check after iteration 1: exit 1"
    );
  std::fs::write(project(lab.dir.path()).join("done"), "").expect("done");
  release.send_replace(true);
  lab.idle().await;
  assert_eq!(
    lab.run("/loop --status").await,
    "Loop: off. Last loop: Loop condition `test -f done` is now satisfied. Loop mode disabled."
  );
  lab.close().await;
}

#[tokio::test]
async fn a_compaction_sends_the_cut_turn_again() {
  let (stuck, mut reached, _release) = gated("never");
  let lab = open(vec![stuck, answer("1"), answer("2"), answer("no")]).await;
  lab.run("/loop 1 go").await;
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  let main = lab.session.main();
  assert!(hold_loop_for_compaction(lab.session.harness(), &main, cx())
    .await
    .expect("hold"));
  main
    .abort(ConversationAbortOptions::default(), cx())
    .await
    .expect("abort");
  lab.idle().await;
  assert_eq!(lab.status().await.state.phase, LoopPhase::Turn);
  resume_loop_after_compaction(lab.session.deps(), &main, cx())
    .await
    .expect("resume");
  lab.idle().await;
  assert_eq!(lab.sent().await, sends("go", &[1, 1, 2]));
  assert_eq!(
    lab.notices().await,
    vec!["Loop limit reached. Loop mode disabled.".to_owned()]
  );
  let doc = read_doc(lab.session.harness(), &LOOP_MODE_DOC, main.id(), cx())
    .await
    .expect("read")
    .expect("the loop document");
  assert_eq!((doc.held, doc.resends), (false, 1));
  lab.close().await;
}

#[tokio::test]
async fn malformed_arguments_start_no_loop() {
  let lab = open(vec![answer("no")]).await;
  assert_eq!(
        lab.run("/loop --until").await,
        "Command failed: --until needs a condition: a quoted command (/loop --until 'bun test') or the condition in words (/loop --until the tests pass)."
    );
  assert_eq!(
    lab.run("/loop 0").await,
    "Command failed: Loop count must be a positive integer."
  );
  assert_eq!(lab.status().await, LoopStatus::default());
  assert_eq!(lab.provider.get_pending_response_count(), 1);
  lab.close().await;
}
