//! The summarize request's wall-clock deadline (`maxRequestMs`): a provider
//! stream that keeps sending events never trips the stream-idle deadline,
//! so the request needs its own bound, and the generation waiting on a
//! blocking compaction must stop waiting within it.

use super::{answer, gated, history, kinds, live, open, submit, text, OpenOptions, BLOCKING};
use crate::harness::live::LiveState;
use crate::harness::tests::support::context;
use crate::harness::tests::task_support::{deferred, Deferred};
use crate::harness::types::CompactionPolicy;
use crate::types::SubmissionStatus;
use eukhe_chord::json::JsonValue;

/// A compaction whose summarize request runs past its deadline fails the
/// task with `summary_deadline`, and the blocking generation settles
/// unanswered with `model_error` — within the deadline, not within the
/// hold the scripted response would otherwise spend.
#[tokio::test]
async fn a_summarize_request_past_its_deadline_fails_the_compaction_and_unblocks_the_generation() {
    let chat = open(OpenOptions {
        context_window: Some(1000),
        ..OpenOptions::default()
    })
    .await;
    history(&chat).await;
    // Blocking threshold: the next input blocks to compact. The summarize
    // request holds past a 50 ms deadline; before the deadline the request
    // ran until the hold released.
    chat.set_policy(CompactionPolicy {
        max_request_ms: 50.0,
        ..BLOCKING
    });
    let gate: Deferred = deferred();
    chat.faux
        .summary(gated(&gate, answer("late summary"), None));
    let input = submit(&chat, &text("u4", 100)).await;
    let settled = input.wait(context()).await.unwrap();
    assert_eq!(
        (
            settled.state.status(),
            settled.state.reason(),
            settled.state.detail()
        ),
        (
            SubmissionStatus::Unanswered,
            Some("model_error"),
            Some(&JsonValue::from(
                "Compaction failed: Summarization exceeded its 0.05s deadline"
            ))
        )
    );
    // One summarize request went out; no summary landed.
    assert_eq!(chat.faux.summary_requests().len(), 1);
    assert!(!kinds(&chat.root)
        .await
        .iter()
        .any(|kind| kind == "pi.compaction"));
    assert_eq!(live(&chat).await, LiveState::default());
    chat.harness.close(context()).await.unwrap();
}

/// A deadline of `0` sends none: the same hold runs until the gate
/// releases, and the compaction completes.
#[tokio::test]
async fn a_zero_deadline_sends_none() {
    let chat = open(OpenOptions {
        context_window: Some(1000),
        ..OpenOptions::default()
    })
    .await;
    history(&chat).await;
    chat.set_policy(CompactionPolicy {
        max_request_ms: 0.0,
        ..BLOCKING
    });
    let gate: Deferred = deferred();
    chat.faux
        .summary(gated(&gate, answer("patient summary"), None));
    // After the summary the generation resumes and asks the model again.
    chat.faux.agent(answer("a4"));
    let release = tokio::spawn({
        let gate = gate.clone();
        async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            gate.resolve(());
        }
    });
    let input = submit(&chat, &text("u4", 100)).await;
    let settled = input.wait(context()).await.unwrap();
    assert_eq!(settled.state.status(), SubmissionStatus::Done);
    release.await.unwrap();
    chat.harness.close(context()).await.unwrap();
}
