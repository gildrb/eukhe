//! The work-left Director on a real Harness with faux models and a
//! scripted final-answer judge (recorded replies): an answer that asks to
//! go on continues the run with no user input; an answer the judge reads
//! as done, or gives no verdict on, stands, and so does one that leaves
//! only the user's steps; a run that only read, or has input queued, is
//! never judged; the progress check ends a chain that makes no new tool
//! result.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::providers::faux::{
    faux_assistant_message, faux_tool_call, FauxAssistantMessageOptions, FauxResponseStep,
};
use eukhe_ai::typebox::{TSchema, Type};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::define::{define_extension, define_tool, hook};
use eukhe_durable::harness::types::{
    Extension, GenerationHooks, InputSubmissionDraft, ToolExecutionResult, ToolRegistration,
    WhenBusy,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::storage::MemoryStorage;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{
    AssistantMessage, JsonObject, StopReason, TextContent, ToolResultMessage, UserContent,
    UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::work_left::{work_left_hook, WorkLeftHost};
use super::{
    director_state, left_continuation, run_left, tool_acted, DirectorLimits, WorkLeftOutcome,
    DIRECTOR_NOTICE_CUSTOM_TYPE,
};
use crate::durable::acceptance::{Judge, JudgeQuestion, JudgeReply, JudgeRequest};
use crate::durable::autonomous::tests::{
    answer, entries, setup_with, submit, user_origins, user_texts, Setup,
};
use crate::durable::entries::{input_entry, CUSTOM_ENTRY};

fn cx() -> &'static Context {
    &BACKGROUND_CONTEXT
}

/// The judge's replies, served in order (none left: no verdict), and the
/// answers it was asked to read.
struct ScriptedJudge {
    replies: Mutex<VecDeque<JudgeReply>>,
    asked: Mutex<Vec<String>>,
}

impl ScriptedJudge {
    fn asked(&self) -> Vec<String> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Judge for ScriptedJudge {
    fn judge(&self, request: JudgeRequest, _cx: &Context) -> BoxFuture<'_, JudgeReply> {
        assert_eq!(request.question, JudgeQuestion::WorkLeft);
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.evidence);
        let reply = self
            .replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| JudgeReply::Unavailable("no scripted reply".to_owned()));
        futures::future::ready(reply).boxed()
    }
}

fn verdict(text: &str) -> JudgeReply {
    JudgeReply::Text(text.to_owned())
}

/// A `write` tool: a tool with an effect (it is not a read tool).
fn write_extension() -> Arc<Extension> {
    let schema: TSchema = Type::object(Vec::<(String, TSchema)>::new());
    let tool = define_tool(ToolRegistration::new(
        "write",
        "write tool",
        schema,
        |_, _, _| async {
            Ok(ToolExecutionResult {
                output: Some(vec![UserContentBlock::Text(TextContent::new("written"))]),
                ..ToolExecutionResult::default()
            })
        },
    ));
    define_extension(Extension {
        name: "test.write".to_owned(),
        tools: vec![tool],
        ..Extension::default()
    })
}

fn write_call() -> FauxResponseStep {
    faux_assistant_message(
        faux_tool_call("write", JsonObject::new(), Some("call-write".to_owned())),
        FauxAssistantMessageOptions {
            stop_reason: Some(StopReason::ToolUse),
            ..FauxAssistantMessageOptions::default()
        },
    )
    .into()
}

/// The autonomous extension's setup with the work-left Director's hook in an
/// extension installed after it, judged by `replies`, and the `write` tool.
/// Once a test puts an answer in `rerun`, a hook after the Director's
/// reruns the work-left step of each final answer the Director let stand,
/// in the same generation, with that answer, and keeps what it returned in
/// `reruns`.
struct WorkLeftSetup {
    setup: Setup,
    judge: Arc<ScriptedJudge>,
    rerun: Arc<Mutex<Option<AssistantMessage>>>,
    reruns: Arc<Mutex<Vec<Option<String>>>>,
}

fn work_left_setup(replies: Vec<JudgeReply>) -> WorkLeftSetup {
    let judge = Arc::new(ScriptedJudge {
        replies: Mutex::new(replies.into()),
        asked: Mutex::default(),
    });
    let host_judge: Arc<dyn Judge> = Arc::<ScriptedJudge>::clone(&judge);
    let rerun: Arc<Mutex<Option<AssistantMessage>>> = Arc::default();
    let reruns: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let (with, kept) = (Arc::clone(&rerun), Arc::clone(&reruns));
    let setup = setup_with(move |beside| {
        let host = WorkLeftHost {
            harness: beside.cell.clone(),
            budget: Arc::clone(beside.budget),
            judge: host_judge,
            limits: beside.limits,
            work: Arc::default(),
        };
        let again = host.clone();
        let rerun = hook(
            &*GENERATION_TASK,
            GenerationHooks {
                on_yield: Some(Arc::new(move |_, api, cx| {
                    let (host, with, kept, api, cx) = (
                        again.clone(),
                        Arc::clone(&with),
                        Arc::clone(&kept),
                        api.clone(),
                        cx.clone(),
                    );
                    async move {
                        let answer = with.lock().unwrap_or_else(PoisonError::into_inner).clone();
                        if let Some(answer) = answer {
                            let outcome = host.on_yield(&answer, &api, &cx).await?;
                            kept.lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push(outcome);
                        }
                        Ok(None)
                    }
                    .boxed()
                })),
                ..GenerationHooks::default()
            },
        );
        let work_left = define_extension(Extension {
            name: "test.work_left".to_owned(),
            hooks: vec![work_left_hook(host), rerun],
            ..Extension::default()
        });
        vec![work_left, write_extension()]
    });
    WorkLeftSetup {
        setup,
        judge,
        rerun,
        reruns,
    }
}

/// The texts of the Director's display rows.
fn notices(entries: &[eukhe_durable::types::EntryRecord]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| {
            CUSTOM_ENTRY
                .narrow(entry.clone())
                .expect("eukhe.custom data")
        })
        .filter(|row| row.data().custom_type == DIRECTOR_NOTICE_CUSTOM_TYPE)
        .filter_map(|row| match &row.data().content {
            Some(UserContent::Text(text)) => Some(text.clone()),
            Some(UserContent::Blocks(_)) | None => None,
        })
        .collect()
}

/// Regression: a run that acted and answered "Should I continue with step
/// 2?" stopped until the user came back. The judge reads work left, so the
/// run goes on to a second turn with one harness continuation (never a
/// user message), and that turn's answer, read as done, ends it.
#[tokio::test]
async fn an_answer_that_asks_to_go_on_continues_the_run_without_the_user() {
    let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![
        verdict("FAIL\n- step 2: migrate the callers"),
        verdict("PASS"),
    ]);
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    setup.faux.set_responses(vec![
        write_call(),
        answer("Step 1 is done. Should I continue with step 2?"),
        answer("Step 2 is done: the callers are migrated."),
    ]);

    submit(&root, "migrate the callers in two steps").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    let entries = entries(&root).await;
    assert_eq!(
        (
            user_origins(&entries),
            user_texts(&entries).get(1).cloned(),
            notices(&entries),
            judge.asked(),
            setup.faux.get_pending_response_count(),
        ),
        (
            vec![InputOrigin::User, InputOrigin::Director],
            Some(
                "[director: work left] The final answer leaves task work you can still do now:\n- step 2: migrate the callers\n\nNobody is watching this run to answer a question or grant leave. Do only this work now, deciding what it needs yourself, then give the final answer and state each assumption in it. Start nothing beyond it, and nothing intrusive the user did not ask for: no GUI automation, no acting in other apps, no playing or recording sound. A step that needs the user (their login, credentials, a decision, a physical action) or one you declined for a stated reason stays undone and goes into the final answer."
                    .to_owned()
            ),
            vec![
                "The final answer left task work undone (step 2: migrate the callers); the run went on."
                    .to_owned()
            ],
            vec![
                "Step 1 is done. Should I continue with step 2?".to_owned(),
                "Step 2 is done: the callers are migrated.".to_owned(),
            ],
            0,
        )
    );
    // The last decision is recorded with the stack: the done answer stood.
    let state = director_state(&harness, root.id(), cx())
        .await
        .expect("read");
    assert_eq!(
        state.work_left.map(|record| record.outcome),
        Some(WorkLeftOutcome::Yield)
    );
    harness.close(cx()).await.expect("close");
}

/// An answer the judge reads as done stands, and so does one it gives no
/// verdict on: an unjudged answer never continues.
#[tokio::test]
async fn a_done_or_unjudged_answer_stands() {
    for reply in [
        verdict("PASS"),
        JudgeReply::Unavailable("429 usage limit".to_owned()),
        verdict("maybe"),
    ] {
        let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![reply.clone()]);
        let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
        setup.faux.set_responses(vec![
            write_call(),
            answer("Step 1 is done."),
            answer("unused"),
        ]);

        submit(&root, "do step 1").await;
        harness.wait_for_idle(cx()).await.expect("idle");

        assert_eq!(
            (
                user_origins(&entries(&root).await),
                judge.asked().len(),
                setup.faux.get_pending_response_count(),
                run_left(&harness, &root, cx()).await.expect("read"),
            ),
            (vec![InputOrigin::User], 1, 1, None),
            "{reply:?}"
        );
        harness.close(cx()).await.expect("close");
    }
}

/// The owner's final answer of 2026-11-23, trimmed: the rest needs the
/// user's login, it names what it declined on purpose and why (copying
/// another tool's login, a test dictation that would paste into the
/// focused app), its assumptions, and a next step for the user.
const NEEDS_THE_USERS_LOGIN: &str = "Hex is ready for the new rewrite, but it still can't run it. OpenCode has no model it can use, and connecting one needs your login, which I can't do. One command fixes it:

```
opencode auth login
```

1. **Done:** I restarted Hex so it finds the OpenCode I installed. It's running normally, and the new prompt is saved in `default_mode`.
2. **Not done, on purpose:**
   - I could have copied your Codex login into OpenCode. I didn't, because two programs sharing one login can sign Codex out.
   - I didn't make a test dictation by playing speech into the mic. Hex would paste the result into whatever app has focus, and with no model it would only show the plain-text fallback.
3. **Assumptions:**
   - Leaving `model` unset lets Hex pick a fast model once a provider is connected.

Next: run `opencode auth login`, connect a provider, then dictate one long message and check what Hex pastes.";

/// Regression (the owner's live run of 2026-11-23): the Director read the
/// answer above as work left, listed its sentences (among them "I didn't
/// make a test dictation by playing speech into the mic.") and continued,
/// and the agent then played speech into the mic. An answer that leaves
/// only the user's steps (their login, what the agent declined with a
/// reason, assumptions, a next step for the user) is finished: the judge
/// (its recorded reply) reads PASS and the answer stands, with nothing
/// left and no continuation. So does an answer whose one open item needs
/// the user's login.
#[tokio::test]
async fn an_answer_that_leaves_only_the_users_steps_stands() {
    for left_to_the_user in [
        NEEDS_THE_USERS_LOGIN,
        "The CLI is built and its tests pass. Publishing the crate needs your crates.io login, which I can't do: run `cargo login`, then `cargo publish`.",
    ] {
        let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![verdict("PASS")]);
        let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
        setup.faux.set_responses(vec![
            write_call(),
            answer(left_to_the_user),
            answer("unused"),
        ]);

        submit(&root, "set up the rewrite").await;
        harness.wait_for_idle(cx()).await.expect("idle");

        let entries = entries(&root).await;
        assert_eq!(
            (
                user_origins(&entries),
                notices(&entries),
                judge.asked(),
                setup.faux.get_pending_response_count(),
                run_left(&harness, &root, cx()).await.expect("read"),
            ),
            (
                vec![InputOrigin::User],
                Vec::<String>::new(),
                vec![left_to_the_user.to_owned()],
                1,
                None,
            ),
            "{left_to_the_user}"
        );
        harness.close(cx()).await.expect("close");
    }
}

/// A failing test the agent could fix is work left: the judge (its
/// recorded reply) lists it in its own short words, and the run goes on
/// with exactly those items, told to do only them.
#[tokio::test]
async fn a_failing_test_the_agent_can_fix_is_still_work_left() {
    let items = [
        "Fix the parser panic on empty input lines".to_owned(),
        "Get the failing parse_empty_line test passing".to_owned(),
    ];
    let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![
        verdict(&format!("FAIL\n{}", items.join("\n"))),
        verdict("PASS"),
    ]);
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    let failing = "Implemented the parser and the CLI flags. `cargo test` shows 41 passed, 1 failed: `parse_empty_line` panics on an empty input line. I haven't fixed that yet; the rest is done.";
    setup.faux.set_responses(vec![
        write_call(),
        answer(failing),
        answer("Fixed parse_empty_line; `cargo test` passes all 42 tests."),
    ]);

    submit(&root, "implement the parser").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    let entries = entries(&root).await;
    assert_eq!(
        (
            user_origins(&entries),
            user_texts(&entries).get(1).cloned(),
            notices(&entries),
            judge.asked().len(),
            setup.faux.get_pending_response_count(),
        ),
        (
            vec![InputOrigin::User, InputOrigin::Director],
            Some(left_continuation(&items)),
            vec![format!(
                "The final answer left task work undone ({}); the run went on.",
                items.join("; ")
            )],
            2,
            0,
        )
    );
    harness.close(cx()).await.expect("close");
}

/// A run that only answered (no tool call with an effect since the user's
/// message) is never judged: its question stands for the user.
#[tokio::test]
async fn a_run_that_did_not_act_is_never_judged() {
    let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![verdict("FAIL\n- everything")]);
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    setup.faux.set_responses(vec![
        answer("Which of the two designs do you mean?"),
        answer("unused"),
    ]);

    submit(&root, "build the design").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    assert_eq!(
        (
            user_origins(&entries(&root).await),
            judge.asked(),
            setup.faux.get_pending_response_count(),
        ),
        (vec![InputOrigin::User], Vec::<String>::new(), 1)
    );
    harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_signal_greeting_does_not_resume_work_from_an_earlier_turn() {
    let WorkLeftSetup { setup, judge, .. } =
        work_left_setup(vec![verdict("PASS"), verdict("FAIL\n- change the mapping")]);
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    setup.faux.set_responses(vec![
        write_call(),
        answer("Saved the config."),
        answer("Hello. I can also change the mapping."),
        answer("Changed the mapping."),
    ]);
    submit(&root, "save the config").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    let content = UserContent::Text("hey".to_owned());
    let entry = input_entry(
        "signal",
        content.clone(),
        /*display*/ true,
        None,
        InputOrigin::User,
    )
    .expect("Signal input");
    root.submit(
        InputSubmissionDraft {
            request_id: None,
            content,
            when_busy: None,
            origin: InputOrigin::User,
            entry: Some(entry),
        },
        cx(),
    )
    .await
    .expect("admitted")
    .wait(cx())
    .await
    .expect("settled");
    harness.wait_for_idle(cx()).await.expect("idle");
    assert_eq!(judge.asked(), ["Saved the config."]);
    assert_eq!(setup.faux.get_pending_response_count(), 1);
    harness.close(cx()).await.expect("close");
}

/// User input queued while the answer streams owns the boundary: the
/// answer is not judged and the queued message runs next.
#[tokio::test]
async fn queued_user_input_holds_the_answer() {
    let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![verdict("FAIL\n- step 2")]);
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    let queuing = root.clone();
    let queue_then_answer = FauxResponseStep::Factory(Arc::new(move |_, _, _, _| {
        let root = queuing.clone();
        async move {
            root.submit(
                InputSubmissionDraft {
                    request_id: None,
                    content: UserContent::Text("also update the docs".to_owned()),
                    when_busy: Some(WhenBusy::FollowUp),
                    origin: InputOrigin::User,
                    entry: None,
                },
                cx(),
            )
            .await
            .expect("the follow-up is admitted");
            Ok(faux_assistant_message(
                "Step 1 is done. Should I continue with step 2?",
                FauxAssistantMessageOptions::default(),
            ))
        }
        .boxed()
    }));
    setup.faux.set_responses(vec![
        write_call(),
        queue_then_answer,
        answer("The docs are updated."),
    ]);

    submit(&root, "do both steps").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    assert_eq!(
        (
            user_origins(&entries(&root).await),
            judge.asked(),
            setup.faux.get_pending_response_count(),
        ),
        (
            vec![InputOrigin::User, InputOrigin::User],
            Vec::<String>::new(),
            0
        )
    );
    harness.close(cx()).await.expect("close");
}

/// The progress check ends the chain: after `directors.stallSteps`
/// continuations in a row with no new tool result the run yields and its
/// final answer stands, unjudged.
#[tokio::test]
async fn the_chain_ends_after_stall_steps_continuations_without_new_work() {
    let WorkLeftSetup { setup, judge, .. } = work_left_setup(vec![
        verdict("FAIL\n- step 2"),
        verdict("FAIL\n- step 2"),
        verdict("FAIL\n- step 2"),
    ]);
    *setup.limits.lock().unwrap_or_else(PoisonError::into_inner) = DirectorLimits {
        stall_steps: 2,
        ..DirectorLimits::default()
    };
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    let asks = "Step 1 is done. Shall I go on with step 2?";
    setup.faux.set_responses(vec![
        write_call(),
        answer(asks),
        answer(asks),
        answer(asks),
        answer("unused"),
    ]);

    submit(&root, "do both steps").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    assert_eq!(
        (
            user_origins(&entries(&root).await),
            judge.asked().len(),
            setup.faux.get_pending_response_count(),
            run_left(&harness, &root, cx()).await.expect("read"),
        ),
        (
            vec![
                InputOrigin::User,
                InputOrigin::Director,
                InputOrigin::Director
            ],
            2,
            1,
            Some(vec![
                "no progress: 2 continuations in a row made no tool call with a new result"
                    .to_owned()
            ]),
        )
    );
    harness.close(cx()).await.expect("close");
}

/// The run's report tells what the run last found left: an answer read as
/// leaving work continues the run, and the next one, with the Director
/// loop out of steps, stands unread and keeps the items. The next run
/// clears them as it starts. A Director state written before the run's
/// report kept them still decodes and tells nothing.
#[tokio::test]
async fn the_report_keeps_what_the_run_last_found_left_until_the_next_run() {
    let WorkLeftSetup { setup, judge, .. } =
        work_left_setup(vec![verdict("FAIL\n- step 2: migrate the callers")]);
    *setup.limits.lock().unwrap_or_else(PoisonError::into_inner) = DirectorLimits {
        max_steps: 1,
        ..DirectorLimits::default()
    };
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    let during: Arc<Mutex<Option<Option<Vec<String>>>>> = Arc::default();
    let (reader, conversation, kept) = (harness.clone(), root.clone(), Arc::clone(&during));
    let read_then_answer = FauxResponseStep::Factory(Arc::new(move |_, _, _, _| {
        let (harness, root, kept) = (reader.clone(), conversation.clone(), Arc::clone(&kept));
        async move {
            let left = run_left(&harness, &root, cx()).await.expect("read");
            *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(left);
            Ok(faux_assistant_message(
                "You are welcome.",
                FauxAssistantMessageOptions::default(),
            ))
        }
        .boxed()
    }));
    setup.faux.set_responses(vec![
        write_call(),
        answer("Step 1 is done. Should I continue with step 2?"),
        answer("Step 2 is half done."),
        read_then_answer,
    ]);

    submit(&root, "migrate the callers in two steps").await;
    harness.wait_for_idle(cx()).await.expect("idle");
    let after_run = run_left(&harness, &root, cx()).await.expect("read");
    let mut old = serde_json::to_value(
        director_state(&harness, root.id(), cx())
            .await
            .expect("read"),
    )
    .expect("json");
    old.as_object_mut()
        .expect("an object")
        .remove("foundLeft")
        .expect("what the run found left");
    let old: super::DirectorState = serde_json::from_value(old).expect("an old state decodes");
    submit(&root, "thanks").await;
    harness.wait_for_idle(cx()).await.expect("idle");
    let during = during
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();

    assert_eq!(
        (
            after_run,
            during,
            run_left(&harness, &root, cx()).await.expect("read"),
            old.found_left,
            judge.asked().len(),
        ),
        (
            Some(vec!["step 2: migrate the callers".to_owned()]),
            Some(None),
            None,
            None,
            1,
        )
    );
    harness.close(cx()).await.expect("close");
}

/// A rerun of a generation (a crash between the decision's commit and the
/// run's next step) repeats the decision recorded in `eukhe.directors`:
/// the judge is not asked again, whatever the answer now reads. The rerun
/// runs the step again in the generation the decision was recorded for.
#[tokio::test]
async fn a_rerun_repeats_the_recorded_decision() {
    let WorkLeftSetup {
        setup,
        judge,
        rerun,
        reruns,
    } = work_left_setup(vec![verdict("PASS"), verdict("FAIL\n- step 2")]);
    *rerun.lock().unwrap_or_else(PoisonError::into_inner) = Some(faux_assistant_message(
        "Should I continue with step 2?",
        FauxAssistantMessageOptions::default(),
    ));
    let (harness, root) = setup.open(Arc::new(MemoryStorage::new())).await;
    setup
        .faux
        .set_responses(vec![write_call(), answer("Step 1 is done.")]);

    submit(&root, "do step 1").await;
    harness.wait_for_idle(cx()).await.expect("idle");

    assert_eq!(
        (
            reruns
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            judge.asked()
        ),
        (vec![None], vec!["Step 1 is done.".to_owned()])
    );
    harness.close(cx()).await.expect("close");
}

/// A call acts unless it only read: the read tools never act, a `bash`
/// call acts once a step has an effect other than reading (or its steps
/// are not recorded), every other tool acts.
#[test]
fn a_call_acts_unless_it_only_read() {
    let result = |tool: &str, details: Option<serde_json::Value>| ToolResultMessage {
        tool_call_id: "call-1".to_owned(),
        tool_name: tool.to_owned(),
        content: Vec::new(),
        details,
        usage: None,
        nested_calls: None,
        is_error: false,
        timestamp: 0,
        duration_ms: None,
    };
    let steps = |effects: &[&[&str]]| {
        Some(serde_json::json!({
            "steps": effects
                .iter()
                .map(|effects| serde_json::json!({ "effects": effects }))
                .collect::<Vec<_>>()
        }))
    };
    let acted: Vec<bool> = [
        result("read", None),
        result("grep", None),
        result("bash", steps(&[&["read"], &["read"]])),
        result("bash", steps(&[&["read"], &["read", "write"]])),
        result("bash", steps(&[&["exec"]])),
        result("bash", None),
        result("edit", None),
        result("python", None),
    ]
    .iter()
    .map(tool_acted)
    .collect();
    assert_eq!(acted, [false, false, false, true, true, true, true, true]);
}
