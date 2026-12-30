use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use crate::execution::kernel::shared::lock;

use eukhe_types::pi_ai::{AssistantContentBlock, Usage};

use super::*;

#[derive(Default)]
pub(crate) struct Scripted {
  replies: Mutex<VecDeque<anyhow::Result<AssistantMessage>>>,
  requests: Mutex<Vec<Context>>,
  times: Mutex<Vec<tokio::time::Instant>>,
  asked: tokio::sync::Notify,
}

impl Scripted {
  pub(crate) fn with(replies: Vec<anyhow::Result<AssistantMessage>>) -> Arc<Scripted> {
    Arc::new(Scripted {
      replies: Mutex::new(replies.into()),
      ..Scripted::default()
    })
  }

  pub(crate) fn requests(&self) -> Vec<Context> {
    lock(&self.requests).clone()
  }

  pub(crate) fn times(&self) -> Vec<tokio::time::Instant> {
    lock(&self.times).clone()
  }

  pub(crate) async fn requested(&self, count: usize) -> Vec<Context> {
    loop {
      let asked = self.asked.notified();
      let requests = self.requests();
      if requests.len() >= count {
        return requests;
      }
      asked.await;
    }
  }
}

impl Summarizer for Scripted {
  fn complete(&self, context: Context, mut started: ResponseStarted) -> SummarizerFuture {
    lock(&self.requests).push(context);
    lock(&self.times).push(tokio::time::Instant::now());
    self.asked.notify_waiters();
    started.signal();
    let reply = lock(&self.replies)
      .pop_front()
      .unwrap_or_else(|| Err(anyhow::anyhow!("no scripted reply left")));
    Box::pin(async move { reply })
  }
}

pub(crate) fn reply(text: &str) -> AssistantMessage {
  serde_json::from_value(serde_json::json!({
      "role": "assistant",
      "content": [{"type": "text", "text": text}],
      "api": "faux",
      "provider": "faux",
      "model": "faux",
      "usage": Usage::default(),
      "stopReason": "stop",
      "timestamp": 0,
  }))
  .expect("a faux reply")
}

pub(crate) fn thinking_only() -> AssistantMessage {
  let mut message = reply("");
  message.content = vec![AssistantContentBlock::Thinking(
    serde_json::from_value(serde_json::json!({"type": "thinking", "thinking": "count"}))
      .expect("a thinking block"),
  )];
  message
}

const CONTEXT: &str = "<chat>\n0+1|user: hi\n</chat>";
const TASK: &str = "Compaction: compress message 1";

fn input() -> String {
  format!("user: {}é{}", "a".repeat(NODE - 7), "b".repeat(40))
}

fn request() -> NodeRequest {
  NodeRequest {
    context: CONTEXT.to_string(),
    task: TASK.to_string(),
    input: input(),
  }
}

fn user(blocks: Vec<UserContentBlock>) -> Message {
  Message::User(UserMessage {
    content: UserContent::Blocks(blocks),
    timestamp: 7,
  })
}

fn first_request() -> Context {
  Context {
    system_prompt: Some(compactor_system_prompt()),
    messages: vec![user(vec![
      text_block(CONTEXT.to_string(), None),
      text_block(TASK.to_string(), Some(CacheBreakpoint::Ephemeral)),
    ])],
    tools: None,
  }
}

async fn line_of(summarizer: &dyn Summarizer) -> anyhow::Result<String> {
  build_line(summarizer, &request(), 7, ResponseStarted::default()).await
}

#[tokio::test]
async fn a_line_within_the_limit_is_taken_at_once() {
  let summarizer = Scripted::with(vec![Ok(reply("  user: hi  "))]);
  let line = line_of(summarizer.as_ref()).await.unwrap();
  assert_eq!(
    (line, summarizer.requests()),
    ("user: hi".to_string(), vec![first_request()])
  );
}

#[tokio::test]
async fn an_over_long_line_is_cut_after_one_call() {
  let long = |n: usize| "x".repeat(n);
  let summarizer = Scripted::with(vec![Ok(reply(&long(530))), Ok(reply(&long(100)))]);
  let line = line_of(summarizer.as_ref()).await.unwrap();
  assert_eq!(
    (line, summarizer.requests()),
    (long(NODE), vec![first_request()])
  );
}

#[tokio::test]
async fn failed_replies_fail_and_empty_ones_give_the_input_cut() {
  let mut failed = reply("partial");
  failed.stop_reason = StopReason::Error;
  let mut outcomes = Vec::new();
  for scripted in [
    Ok(reply("   ")),
    Ok(thinking_only()),
    Ok(failed),
    Err(anyhow::anyhow!("overloaded")),
  ] {
    let summarizer = Scripted::with(vec![scripted, Ok(reply("never asked"))]);
    let line = line_of(summarizer.as_ref())
      .await
      .map_err(|error| format!("{error:#}"));
    outcomes.push((line, summarizer.requests().len()));
  }
  let cut = format!("user: {}", "a".repeat(NODE - 7));
  assert_eq!(
    outcomes,
    [
      (Ok(cut.clone()), 1),
      (Ok(cut), 1),
      (
        Err("the compactor model stopped with Error: no error message".to_string()),
        1
      ),
      (Err("overloaded".to_string()), 1),
    ]
  );
}

pub(crate) struct Silent;

impl Summarizer for Silent {
  fn complete(&self, _context: Context, _started: ResponseStarted) -> SummarizerFuture {
    Box::pin(std::future::pending())
  }
}

#[tokio::test(start_paused = true)]
async fn a_model_call_past_its_deadline_fails() {
  let asked = tokio::time::Instant::now();
  let error = line_of(&Silent).await.unwrap_err();
  assert_eq!(
    (format!("{error:#}"), asked.elapsed()),
    (
      "the compactor model did not answer within 600 s".to_string(),
      CALL_DEADLINE
    )
  );
}

#[tokio::test]
async fn the_view_is_marked_at_its_last_whole_block() {
  let mut context = String::from("<chat>\n");
  for at in 0..6 {
    let _ = writeln!(context, "{at}+1|l{at}");
  }
  context.push_str("</chat>");
  let summarizer = Scripted::with(vec![Ok(reply("done"))]);
  build_line(
    summarizer.as_ref(),
    &NodeRequest {
      context,
      task: "task".to_string(),
      input: input(),
    },
    7,
    ResponseStarted::default(),
  )
  .await
  .unwrap();
  assert_eq!(
    summarizer.requests(),
    vec![Context {
      system_prompt: Some(compactor_system_prompt()),
      messages: vec![user(vec![
        text_block(
          "<chat>\n0+1|l0\n1+1|l1\n2+1|l2\n3+1|l3\n".to_string(),
          Some(CacheBreakpoint::Ephemeral)
        ),
        text_block("4+1|l4\n5+1|l5\n</chat>".to_string(), None),
        text_block("task".to_string(), Some(CacheBreakpoint::Ephemeral)),
      ])],
      tools: None,
    }]
  );
}
