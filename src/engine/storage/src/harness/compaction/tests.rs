use std::sync::Arc;

use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_text, faux_thinking, faux_tool_call, FauxAssistantMessageOptions,
};
use eukhe_ai::utils::context_tokens::message_tokens;
use eukhe_bend::rules::infer_threshold::Over;
use eukhe_tokens::{Encoding, Tokenizer};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, IndexMap, JsonObject as PiJsonObject, Message,
  StopReason, SystemContent, SystemMessage, TextContent, ThinkingContent, ToolResultMessage, Usage,
  UserContent, UserContentBlock, UserMessage,
};

use super::{
  context_edits_without_thinking, context_tokens, last_turn_tokens, plan, select_cut,
  serialize_conversation,
};
use crate::harness::agent::DEFAULT_COMPACTION_POLICY;
use crate::harness::context::order_tool_results;
use crate::harness::types::{BackgroundMargin, CompactionPolicy, ContextView};
use crate::types::{ContextEditAction, ConversationId, EntryId, EntryRecord};

pub(crate) fn text(label: &str, tokens: usize) -> String {
  let label_tokens = usize::try_from(Encoding::O200kBase.count(label)).unwrap_or(usize::MAX);
  format!(
    "{label}{}",
    " the".repeat(tokens.saturating_sub(label_tokens))
  )
}

struct Ids(u64);

impl Ids {
  fn entry(&mut self, kind: &str, model: Vec<Message>, head: Option<u64>) -> EntryRecord {
    self.0 += 1;
    EntryRecord {
      model: Some(model),
      data: None,
      edits: None,
      kind: kind.to_owned(),
      id: EntryId::from_number(self.0),
      conversation_id: ConversationId::from_number(1),
      head: head.map(EntryId::from_number),
      by_task_id: None,
    }
  }
}

fn user(content: impl Into<String>) -> Message {
  Message::User(UserMessage {
    content: UserContent::Text(content.into()),
    timestamp: 0,
  })
}

fn assistant(content: &str, calls: &[&str], stop_reason: StopReason) -> Message {
  let mut blocks = vec![faux_text(content)];
  blocks.extend(
    calls
      .iter()
      .map(|id| faux_tool_call("read", PiJsonObject::new(), Some((*id).to_owned()))),
  );
  let message: AssistantMessage = AssistantMessage {
    stop_reason,
    ..faux_assistant_message(blocks, FauxAssistantMessageOptions::default())
  };
  Message::Assistant(message)
}

fn answer(content: &str) -> Message {
  assistant(content, &[], StopReason::Stop)
}

fn calling(content: &str, calls: &[&str]) -> Message {
  assistant(content, calls, StopReason::Stop)
}

fn tool_result(call_id: &str, content: impl Into<String>) -> Message {
  let content: String = content.into();
  Message::ToolResult(ToolResultMessage {
    tool_call_id: call_id.to_owned(),
    tool_name: "read".to_owned(),
    content: vec![UserContentBlock::Text(TextContent::new(content))],
    details: None,
    usage: None,
    nested_calls: None,
    is_error: false,
    timestamp: 0,
    duration_ms: None,
  })
}

fn system_sections(section: String) -> Message {
  let mut sections = IndexMap::new();
  sections.insert("s".to_owned(), Some(section));
  Message::System(SystemMessage {
    content: SystemContent::Text(String::new()),
    sections: Some(sections),
    tools_added: None,
    tools_removed: None,
    timestamp: 0,
  })
}

fn is_excluded(message: &Message) -> bool {
  matches!(
      message,
      Message::Assistant(assistant)
          if matches!(assistant.stop_reason, StopReason::Error | StopReason::Aborted | StopReason::Deferred)
  )
}

fn view(entries: Vec<EntryRecord>, head: Option<EntryRecord>) -> ContextView {
  let head = head.map(Arc::new);
  let all: Vec<Arc<EntryRecord>> = head
    .iter()
    .cloned()
    .chain(entries.into_iter().map(Arc::new))
    .collect();
  let contributions: Vec<Arc<[Arc<Message>]>> = all
    .iter()
    .map(|record| {
      record
        .model
        .iter()
        .flatten()
        .filter(|message| !is_excluded(message))
        .cloned()
        .map(Arc::new)
        .collect()
    })
    .collect();
  let flat: Vec<Arc<Message>> = contributions
    .iter()
    .flat_map(|c| c.iter().cloned())
    .collect();
  ContextView {
    head,
    entries: all,
    messages: order_tool_results(&flat),
    contributions,
  }
}

fn cut(view: &ContextView, keep: f64) -> Option<usize> {
  select_cut(
    view,
    &CompactionPolicy {
      keep_recent_tokens: keep,
      ..DEFAULT_COMPACTION_POLICY
    },
    0,
    &Tokenizer::unknown_model(),
  )
}

#[test]
fn keeps_at_most_keep_recent_tokens_from_the_newest_entry() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user(text("1", 10))], None),
    ids.entry("pi.assistant", vec![calling("2", &["c1"])], None),
    ids.entry(
      "pi.tool-result",
      vec![tool_result("c1", text("3", 3000))],
      None,
    ),
    ids.entry("pi.assistant", vec![answer(&text("4", 10))], None),
    ids.entry("pi.user", vec![user(text("5", 10))], None),
    ids.entry("pi.assistant", vec![answer(&text("6", 10))], None),
  ];
  assert_eq!(cut(&view(entries, None), 2000.0), Some(3));
}

#[test]
fn cuts_at_a_user_entry() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user(text("u1", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a1", 100))], None),
    ids.entry("pi.user", vec![user(text("u2", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a2", 100))], None),
  ];
  assert_eq!(cut(&view(entries, None), 250.0), Some(2));
}

#[test]
fn cuts_at_an_assistant_in_the_middle_of_one_long_run_and_never_at_a_tool_result() {
  let mut ids = Ids(0);
  let mut entries = vec![ids.entry("pi.user", vec![user("do it")], None)];
  for index in 0..5 {
    let call = format!("c{index}");
    entries.push(ids.entry(
      "pi.assistant",
      vec![calling(&format!("step {index}"), &[call.as_str()])],
      None,
    ));
    entries.push(ids.entry(
      "pi.tool-result",
      vec![tool_result(&call, text(&format!("r{index}"), 100))],
      None,
    ));
  }
  let cut = cut(&view(entries.clone(), None), 150.0).expect("a cut");
  assert_eq!(entries[cut].kind, "pi.assistant");
  assert_eq!(cut, 9);
}

#[test]
fn keeps_a_huge_last_tool_result_together_with_its_assistant() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user("u")], None),
    ids.entry("pi.assistant", vec![calling("a", &["c"])], None),
    ids.entry(
      "pi.tool-result",
      vec![tool_result("c", text("big", 5000))],
      None,
    ),
  ];
  assert_eq!(cut(&view(entries, None), 100.0), Some(1));
}

#[test]
fn never_cuts_at_a_system_entry_or_an_excluded_error_or_aborted_answer() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user(text("u1", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a1", 100))], None),
    ids.entry("pi.system", vec![system_sections(text("s", 100))], None),
    ids.entry(
      "pi.assistant",
      vec![assistant(&text("err", 100), &[], StopReason::Error)],
      None,
    ),
    ids.entry(
      "pi.assistant",
      vec![assistant(&text("stopped", 100), &[], StopReason::Aborted)],
      None,
    ),
    ids.entry("pi.assistant", vec![answer(&text("a2", 100))], None),
  ];
  assert_eq!(cut(&view(entries, None), 150.0), Some(5));
}

#[test]
fn follows_edited_contributions_an_omitted_entry_adds_nothing_and_is_no_candidate() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user(text("u1", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a1", 100))], None),
    ids.entry("pi.user", vec![user(text("u2", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a2", 100))], None),
  ];
  let plain = view(entries, None);
  assert_eq!(cut(&plain, 250.0), Some(2));
  let contributions: Vec<Arc<[Arc<Message>]>> = plain
    .contributions
    .iter()
    .enumerate()
    .map(|(index, messages)| {
      if index == 2 {
        Arc::from([])
      } else {
        Arc::clone(messages)
      }
    })
    .collect();
  let flat: Vec<Arc<Message>> = contributions
    .iter()
    .flat_map(|c| c.iter().cloned())
    .collect();
  let omitted = ContextView {
    messages: order_tool_results(&flat),
    contributions,
    ..plain
  };
  assert_eq!(cut(&omitted, 250.0), Some(1));
}

#[test]
fn does_not_cut_at_a_user_entry_that_a_result_of_the_preceding_call_still_follows() {
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.user", vec![user(text("u1", 100))], None),
    ids.entry("pi.assistant", vec![calling("a", &["c"])], None),
    ids.entry("pi.user", vec![user(text("steer", 100))], None),
    ids.entry(
      "pi.tool-result",
      vec![tool_result("c", text("r", 100))],
      None,
    ),
    ids.entry("pi.assistant", vec![answer(&text("a2", 100))], None),
  ];
  assert_eq!(cut(&view(entries, None), 250.0), Some(4));
}

#[test]
fn finds_nothing_when_the_budget_is_never_reached_or_only_the_marker_precedes_the_cut() {
  let mut ids = Ids(0);
  let small = vec![
    ids.entry("pi.user", vec![user("hi")], None),
    ids.entry("pi.assistant", vec![answer("hello")], None),
  ];
  assert_eq!(cut(&view(small, None), 150.0), None);
  let marker = ids.entry("pi.compaction", vec![user("summary")], Some(0));
  let only = vec![ids.entry("pi.user", vec![user(text("u", 200))], None)];
  assert_eq!(cut(&view(only, Some(marker)), 150.0), None);
}

#[test]
fn summarizes_an_earlier_summary_marker_first() {
  let mut ids = Ids(0);
  let marker = ids.entry("pi.compaction", vec![user("EARLIER")], Some(0));
  let kept = vec![
    ids.entry("pi.user", vec![user(text("u1", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a1", 100))], None),
    ids.entry("pi.user", vec![user(text("u2", 100))], None),
    ids.entry("pi.assistant", vec![answer(&text("a2", 100))], None),
  ];
  let selected = view(kept, Some(marker));
  assert_eq!(cut(&selected, 250.0), Some(3));
  let prefix: Vec<Message> = selected.contributions[..3]
    .iter()
    .flat_map(|contribution| contribution.iter().map(|message| Message::clone(message)))
    .collect();
  assert!(serialize_conversation(&prefix).starts_with("[User]: EARLIER"));
}

#[test]
fn writes_a_transcript_truncates_tool_results_and_omits_system_messages_and_thinking() {
  let mut arguments = PiJsonObject::new();
  arguments.insert("path".to_owned(), "a.ts".into());
  let call = faux_tool_call("read", arguments, Some("c".to_owned()));
  let messages = vec![
    system_sections("hidden".to_owned()),
    user("hello"),
    Message::Assistant(faux_assistant_message(
      vec![faux_thinking("hmm"), faux_text("sure"), call],
      FauxAssistantMessageOptions::default(),
    )),
    tool_result("c", "y".repeat(2500)),
  ];
  assert_eq!(
    serialize_conversation(&messages),
    format!(
      "[User]: hello\n\n[Assistant]: sure\n\n[Assistant tool calls]: read(path=\"a.ts\")\n\n[Tool result]: {}\n\n[... 500 more characters truncated]",
      "y".repeat(2000)
    )
  );
}

fn counted_answer(content: &str, total: u64) -> Message {
  Message::Assistant(AssistantMessage {
    usage: Usage {
      total_tokens: total,
      ..Usage::default()
    },
    ..faux_assistant_message(
      vec![faux_text(content)],
      FauxAssistantMessageOptions::default(),
    )
  })
}

const WINDOW: u64 = 80_000;
const EUKHE: CompactionPolicy = CompactionPolicy {
  trigger_tokens: None,
  keep_recent_tokens: 40_000.0,
  background: BackgroundMargin::WindowPercent(10.0),
  ..DEFAULT_COMPACTION_POLICY
};

#[test]
fn a_compaction_counts_pastes_exactly_and_keeps_the_context_within_the_target() {
  let tokenizer = Tokenizer::unknown_model();
  let mut ids = Ids(0);
  let paste = |label: &str| user(text(label, 18_000));
  let entries = vec![
    ids.entry("pi.system", vec![system_sections(text("sys", 5000))], None),
    ids.entry("pi.user", vec![paste("A")], None),
    ids.entry("pi.assistant", vec![counted_answer("a1", 30_000)], None),
    ids.entry("pi.user", vec![paste("B")], None),
    ids.entry("pi.assistant", vec![counted_answer("a2", 48_300)], None),
    ids.entry("pi.user", vec![paste("C")], None),
    ids.entry("pi.assistant", vec![counted_answer("a3", 66_600)], None),
    ids.entry("pi.user", vec![paste("D")], None),
  ];
  let view = view(entries, None);
  let tokens = context_tokens(&view, &[], &tokenizer);
  assert_eq!(
    (tokens, message_tokens(&tokenizer, &paste("D"))),
    (66_600 + 18_000, 18_000)
  );
  let planned = plan(
    &view,
    &EUKHE,
    WINDOW,
    tokens,
    last_turn_tokens(&view, None),
    &tokenizer,
  );
  assert_eq!(
    planned,
    super::range::Plan {
      over: Over::Blocking,
      cut: Some(7),
    }
  );
  let kept: u64 = view.contributions[7..]
    .iter()
    .flat_map(|contribution| contribution.iter())
    .map(|message| message_tokens(&tokenizer, message))
    .sum();
  assert!(kept <= 27_808, "{kept}");
  assert_eq!(select_cut(&view, &EUKHE, WINDOW, &tokenizer), Some(7));
}

#[test]
fn smaller_provider_count_cannot_hide_growth_before_compaction() {
  let tokenizer = Tokenizer::unknown_model();
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.assistant", vec![counted_answer("full", 983_812)], None),
    ids.entry("pi.user", vec![user(text("paste", 18_000))], None),
    ids.entry("pi.assistant", vec![counted_answer("short", 680_392)], None),
  ];
  let view = view(entries, None);
  assert!(context_tokens(&view, &[], &tokenizer) >= 1_001_812);
}

#[test]
fn a_model_switch_starts_a_new_high_water_mark_even_when_switching_back() {
  use eukhe_types::pi_ai::{Api, ProviderId};

  let tokenizer = Tokenizer::unknown_model();
  for (api, provider, model) in [
    ("faux", "faux", "faux-2"),
    ("faux", "other", "faux-1"),
    ("other", "faux", "faux-1"),
  ] {
    let mut ids = Ids(0);
    let first = ids.entry("pi.assistant", vec![counted_answer("first", 90_000)], None);
    let mut assistant = faux_assistant_message("switched", FauxAssistantMessageOptions::default());
    assistant.usage.total_tokens = 40_000;
    assistant.api = Api::parse(api);
    assistant.provider = ProviderId::parse(provider);
    assistant.model = Arc::from(model);
    let second = ids.entry("pi.assistant", vec![Message::Assistant(assistant)], None);
    let third = ids.entry("pi.assistant", vec![counted_answer("back", 30_000)], None);
    let changed = view(vec![first.clone(), second.clone()], None);
    let returned = view(vec![first, second, third], None);
    assert_eq!(context_tokens(&changed, &[], &tokenizer), 40_000);
    assert_eq!(last_turn_tokens(&returned, None), 30_000);
  }
}

#[test]
fn preflight_recounts_before_the_first_reply_on_a_new_model_or_fork() {
  use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};

  let mut model = faux_provider(RegisterFauxProviderOptions::default()).get_model();
  let mut ids = Ids(0);
  let mut reply = faux_assistant_message("parent", FauxAssistantMessageOptions::default());
  reply.api = model.api.clone();
  reply.provider = model.provider.clone();
  reply.model = model.id.clone();
  reply.usage.total_tokens = 90_000;
  let parent = ids.entry("pi.assistant", vec![Message::Assistant(reply)], None);
  let id = parent.conversation_id;
  let view = view(vec![parent], None);
  let tokenizer = Tokenizer::unknown_model();
  let check = |conversation, model: &eukhe_types::pi_ai::Model, expected| {
    let active = Some((conversation, model));
    assert_eq!(last_turn_tokens(&view, active), expected);
    assert_eq!(
      super::measured_context(&view, [].iter(), &tokenizer, active).1,
      expected
    );
  };
  check(id, &model, 90_000);
  check(ConversationId::from_number(2), &model, 0);
  model.id = "another-model".into();
  check(id, &model, 0);
}

#[test]
fn a_fork_counts_inherited_messages_without_inheriting_the_parent_measurement() {
  let tokenizer = Tokenizer::unknown_model();
  let mut ids = Ids(0);
  let parent = ids.entry("pi.assistant", vec![counted_answer("parent", 90_000)], None);
  let mut child = ids.entry("pi.user", vec![user("child")], None);
  child.conversation_id = ConversationId::from_number(2);
  let fork = view(vec![parent, child], None);
  assert_eq!(
    super::measured_context(&fork, [].iter(), &tokenizer, None),
    (2, 0)
  );
}

#[test]
fn zero_usage_answer_does_not_replace_the_preceding_measured_turn() {
  let tokenizer = Tokenizer::unknown_model();
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.assistant", vec![counted_answer("measured", 19)], None),
    ids.entry(
      "pi.assistant",
      vec![counted_answer(&text("new", 7), 0)],
      None,
    ),
  ];
  let view = view(entries, None);
  let extra = [user(text("planned", 11))];
  assert_eq!(
    super::measured_context(&view, extra.iter(), &tokenizer, None),
    (19 + 7 + 11, 19)
  );
}

fn after_turn(last: u64, paste: usize) -> super::range::Plan {
  let tokenizer = Tokenizer::unknown_model();
  let mut ids = Ids(0);
  let entries = vec![
    ids.entry("pi.system", vec![system_sections(text("sys", 5000))], None),
    ids.entry("pi.user", vec![user(text("A", 8000))], None),
    ids.entry("pi.assistant", vec![counted_answer("a1", last)], None),
    ids.entry("pi.user", vec![user(text("B", paste))], None),
  ];
  let view = view(entries, None);
  let tokens = context_tokens(&view, &[], &tokenizer);
  plan(
    &view,
    &EUKHE,
    WINDOW,
    tokens,
    last_turn_tokens(&view, None),
    &tokenizer,
  )
}

#[test]
fn an_early_compaction_runs_only_when_it_reaches_the_target() {
  let kept_b = |over| super::range::Plan { over, cut: Some(3) };
  assert_eq!(
    [50_000, 60_000, 64_000].map(|last| after_turn(last, 8000)),
    [
      kept_b(Over::Under),
      kept_b(Over::Under),
      kept_b(Over::Blocking)
    ]
  );
}

#[test]
fn compacts_after_the_turn_that_crossed_and_never_lets_a_request_pass_the_window() {
  let kept_b = |over| super::range::Plan { over, cut: Some(3) };
  assert_eq!(
    [
      after_turn(50_000, 20_000),
      after_turn(64_000, 8000),
      after_turn(50_000, 35_000),
    ],
    [
      kept_b(Over::Under),
      kept_b(Over::Blocking),
      kept_b(Over::Blocking)
    ]
  );
}

#[test]
fn legacy_summary_and_retry_checkpoints_resume_without_a_retry_timestamp() {
  use eukhe_chord::json::{from_json, to_json};
  use eukhe_types::pi_ai::ModelThinkingLevel;

  use super::{CompactionCheckpoint, RetryRequest, SummaryRequest};
  use crate::harness::types::{ConversationStreamOptions, ModelRef};

  let request = SummaryRequest {
    attempt: 1,
    model: ModelRef {
      provider: "faux".to_owned(),
      model_id: "faux-1".to_owned(),
    },
    thinking_level: ModelThinkingLevel::Off,
    stream_options: ConversationStreamOptions::default(),
    max_tokens: 800.0,
    tail: EntryId::from_number(7),
    first_kept: EntryId::from_number(5),
    max_request_ms: 300_000.0,
    retry_started_at: None,
  };
  let cases = [
    (CompactionCheckpoint::Select, r#"{"phase":"select"}"#),
    (
      CompactionCheckpoint::Summarize(request.clone()),
      r#"{"phase":"summarize","attempt":1,"model":{"provider":"faux","modelId":"faux-1"},"thinkingLevel":"off","streamOptions":{},"maxTokens":800,"tail":7,"firstKept":5,"maxRequestMs":300000}"#,
    ),
    (
      CompactionCheckpoint::Retry(RetryRequest {
        request,
        until: 1234.5,
      }),
      r#"{"phase":"retry","attempt":1,"model":{"provider":"faux","modelId":"faux-1"},"thinkingLevel":"off","streamOptions":{},"maxTokens":800,"tail":7,"firstKept":5,"maxRequestMs":300000,"until":1234.5}"#,
    ),
  ];
  for (checkpoint, json) in cases {
    let value = to_json(&checkpoint).unwrap();
    assert_eq!(value.to_string(), json);
    assert_eq!(
      from_json::<CompactionCheckpoint>(&value).unwrap(),
      checkpoint
    );
  }
}

#[test]
fn retained_active_context_omits_only_thinking_without_changing_raw_entries() {
  let mut ids = Ids(0);
  let summarized = ids.entry("pi.user", vec![user("old")], None);
  let signed = AssistantContentBlock::Thinking(ThinkingContent {
    thinking: "signed reasoning".into(),
    thinking_signature: Some("signature".to_owned()),
    redacted: None,
  });
  let redacted = AssistantContentBlock::Thinking(ThinkingContent {
    thinking: "[Reasoning redacted]".into(),
    thinking_signature: Some("encrypted".to_owned()),
    redacted: Some(true),
  });
  let calling = ids.entry(
    "pi.assistant",
    vec![Message::Assistant(AssistantMessage {
      content: vec![
        faux_text("kept text"),
        signed,
        redacted,
        faux_tool_call("read", PiJsonObject::new(), Some("call-1".to_owned())),
      ],
      stop_reason: StopReason::ToolUse,
      ..faux_assistant_message(vec![], FauxAssistantMessageOptions::default())
    })],
    None,
  );
  let result = ids.entry(
    "pi.tool-result",
    vec![tool_result("call-1", "result")],
    None,
  );
  let unchanged = ids.entry("pi.assistant", vec![answer("unchanged")], None);
  let calling_id = calling.id;
  let result_id = result.id;
  let raw_assistant = calling.model.as_ref().unwrap()[0]
    .as_assistant()
    .unwrap()
    .clone();
  let expected = Message::Assistant(AssistantMessage {
    content: vec![
      faux_text("kept text"),
      faux_tool_call("read", PiJsonObject::new(), Some("call-1".to_owned())),
    ],
    ..raw_assistant
  });
  let raw = vec![summarized, calling, result, unchanged];
  let original = raw.clone();
  let view = view(raw.clone(), None);
  let edits = context_edits_without_thinking(&view, 1).expect("retained thinking edit");
  assert_eq!(edits.len(), 1);
  assert_eq!(edits[0].target, calling_id);
  assert!(!edits.iter().any(|edit| edit.target == result_id));
  let ContextEditAction::Replace { messages } = &edits[0].action else {
    panic!("expected context replacement");
  };
  assert_eq!(messages, &vec![expected]);
  assert!(view.contributions[2]
    .iter()
    .any(|message| { matches!(message.as_ref(), Message::ToolResult(_)) }));
  assert_eq!(raw, original);
  let Message::Assistant(raw_calling) = &original[1].model.as_ref().unwrap()[0] else {
    panic!("expected raw assistant");
  };
  assert_eq!(raw_calling.content.len(), 4);
  assert!(raw_calling.content.iter().any(|block| {
    matches!(
      block,
      AssistantContentBlock::Thinking(ThinkingContent {
        thinking_signature: Some(_),
        redacted: Some(true),
        ..
      })
    )
  }));
}
