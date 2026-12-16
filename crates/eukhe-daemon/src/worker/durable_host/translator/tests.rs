use eukhe_durable::harness::{summary_request_id, ToolEventCall};
use serde_json::{json, Value};

use super::*;

/// The translator's frames in their wire form.
trait WireFrames {
    fn translate_wire(&mut self, event: &AgentEvent) -> Vec<Value>;
    fn translate_batch_wire(&mut self, events: &[AgentEvent]) -> Vec<Value>;
    fn flush_wire(&mut self) -> Option<Value>;
}

impl WireFrames for EventTranslator {
    fn translate_wire(&mut self, event: &AgentEvent) -> Vec<Value> {
        wire(&self.translate(event))
    }

    fn translate_batch_wire(&mut self, events: &[AgentEvent]) -> Vec<Value> {
        wire(&self.translate_batch(events))
    }

    fn flush_wire(&mut self) -> Option<Value> {
        self.flush()
            .map(|frame| serde_json::to_value(frame).unwrap())
    }
}

fn wire(frames: &[SessionEvent]) -> Vec<Value> {
    frames
        .iter()
        .map(|frame| serde_json::to_value(frame).unwrap())
        .collect()
}

fn usage(total: u64) -> Value {
    json!({
        "input": total, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": total,
        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
    })
}

fn assistant(content: Value, stop_reason: &str, total: u64) -> Value {
    let mut message = json!({
        "role": "assistant", "api": "faux", "provider": "faux",
        "model": "m", "usage": usage(total), "stopReason": stop_reason, "timestamp": 5,
    });
    message["content"] = content;
    message
}

fn entry(id: u64, kind: &str, model: Option<Value>, data: Option<Value>) -> Value {
    let mut entry = json!({ "kind": kind, "id": id, "conversationId": 1 });
    if let Some(model) = model {
        entry["model"] = Value::Array(vec![model]);
    }
    if let Some(data) = data {
        entry["data"] = data;
    }
    entry
}

fn snapshot(entries: Vec<Value>, extra: &Value) -> SnapshotEvent {
    let mut value = json!({
        "tools": [], "nestedTools": [], "compactions": [], "inbox": [], "agent": {},
        "usage": { "models": {}, "tools": {} },
    });
    value["entries"] = Value::Array(entries);
    for (key, field) in extra.as_object().unwrap() {
        value[key] = field.clone();
    }
    serde_json::from_value(value).unwrap()
}

fn event(value: Value) -> AgentEvent {
    serde_json::from_value(value).unwrap()
}

fn translator(mode: CoalesceMode) -> EventTranslator {
    EventTranslator::new(&snapshot(Vec::new(), &json!({})), mode)
}

fn update(changes: Value) -> AgentEvent {
    let mut value = json!({ "type": "message_update", "usage": usage(3) });
    value["changes"] = changes;
    event(value)
}

fn types(frames: &[Value]) -> Vec<&str> {
    frames
        .iter()
        .map(|frame| frame["type"].as_str().unwrap())
        .collect()
}

fn stream_kinds(frames: &[Value]) -> Vec<&str> {
    frames
        .iter()
        .map(|frame| frame["assistantMessageEvent"]["type"].as_str().unwrap())
        .collect()
}

fn start_streaming(translator: &mut EventTranslator) -> Vec<Value> {
    translator.translate_wire(&event(json!({
        "type": "message_start",
        "message": assistant(json!([]), "pending", 0),
    })))
}

#[test]
fn streaming_builds_the_partial_from_text_thinking_and_toolcall_changes() {
    let mut translator = translator(CoalesceMode::Immediate);
    let started = translator.translate_wire(&event(json!({ "type": "run_start", "inputs": [3] })));
    assert_eq!(started, [json!({ "type": "agent_start" })]);
    let start = start_streaming(&mut translator);
    assert_eq!(types(&start), ["message_start"]);
    assert_eq!(
        start[0]["assistantMessageEvent"],
        json!({ "type": "start" })
    );
    // The streaming partial's `pending` stop reason is shown as `stop`.
    assert_eq!(start[0]["message"]["stopReason"], "stop");

    let frames = translator.translate_wire(&update(json!([
        { "type": "thinking_start", "contentIndex": 0, "block": { "type": "thinking", "thinking": "" } },
        { "type": "thinking_delta", "contentIndex": 0, "delta": "plan" },
        { "type": "block", "contentIndex": 0, "block": { "type": "thinking", "thinking": "plan!" } },
        { "type": "text_start", "contentIndex": 1, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 1, "delta": "hi" },
        { "type": "toolcall_start", "contentIndex": 2,
          "block": { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "" } } },
        { "type": "toolcall_delta", "contentIndex": 2, "path": ["command"], "delta": "ls" },
    ])));
    assert_eq!(
        stream_kinds(&frames),
        [
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "toolcall_start",
            "toolcall_delta"
        ]
    );
    assert!(frames.iter().all(|frame| frame["type"] == "message_update"));
    assert_eq!(frames[1]["assistantMessageEvent"]["delta"], "plan");
    assert_eq!(frames[1]["message"]["content"][0]["thinking"], "plan");
    assert!(frames[2]["assistantMessageEvent"].get("delta").is_none());
    assert_eq!(frames[6]["assistantMessageEvent"]["delta"], "ls");
    // Each frame carries the full partial after its change.
    assert_eq!(
        frames[6]["message"]["content"],
        json!([
            { "type": "thinking", "thinking": "plan!" },
            { "type": "text", "text": "hi" },
            { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } },
        ])
    );
    assert_eq!(frames[6]["message"]["usage"]["totalTokens"], 3);
    let partial = translator.mirror().partial.as_ref().unwrap();
    assert_eq!(partial.content.len(), 3);
    assert_eq!(partial.usage.total_tokens, 3);
    assert!(!translator.has_parked());
}

#[test]
fn coalescing_merges_same_kind_and_replaces_on_a_kind_switch() {
    let mut translator = translator(CoalesceMode::Coalesced);
    start_streaming(&mut translator);
    let parked = translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
    ])));
    assert_eq!(parked.len(), 0);
    assert!(translator.has_parked());
    for delta in ["a", "b"] {
        let frames = translator.translate_wire(&update(json!([
            { "type": "text_delta", "contentIndex": 0, "delta": delta },
        ])));
        assert_eq!(frames.len(), 0);
    }
    let flushed = translator.flush_wire().unwrap();
    assert_eq!(
        flushed["assistantMessageEvent"],
        json!({ "type": "text_delta", "delta": "ab" })
    );
    assert_eq!(flushed["message"]["content"][0]["text"], "ab");
    assert!(translator.flush_wire().is_none());
    assert!(!translator.has_parked());

    // A kind switch replaces the parked update.
    translator.translate_wire(&update(json!([
        { "type": "text_delta", "contentIndex": 0, "delta": "c" },
        { "type": "thinking_start", "contentIndex": 1, "block": { "type": "thinking", "thinking": "" } },
    ])));
    let flushed = translator.flush_wire().unwrap();
    assert_eq!(
        flushed["assistantMessageEvent"],
        json!({ "type": "thinking_start" })
    );
    assert_eq!(flushed["message"]["content"][0]["text"], "abc");
}

#[test]
fn coalescing_flushes_before_block_ends_and_message_end() {
    let mut translator = translator(CoalesceMode::Coalesced);
    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "thinking_start", "contentIndex": 0, "block": { "type": "thinking", "thinking": "" } },
        { "type": "thinking_delta", "contentIndex": 0, "delta": "x" },
    ])));
    let frames = translator.translate_wire(&update(json!([
        { "type": "thinking_delta", "contentIndex": 0, "delta": "y" },
        { "type": "block", "contentIndex": 0, "block": { "type": "thinking", "thinking": "xy" } },
    ])));
    assert_eq!(stream_kinds(&frames), ["thinking_delta", "thinking_end"]);
    assert_eq!(frames[0]["assistantMessageEvent"]["delta"], "xy");
    assert!(!translator.has_parked());

    translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 1, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 1, "delta": "done" },
    ])));
    assert!(translator.has_parked());
    let final_message = assistant(
        json!([{ "type": "thinking", "thinking": "xy" }, { "type": "text", "text": "done" }]),
        "stop",
        9,
    );
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(final_message.clone()), None),
    })));
    assert_eq!(types(&frames), ["message_update", "message_end"]);
    assert_eq!(
        frames[0]["assistantMessageEvent"],
        json!({ "type": "text_delta", "delta": "done" })
    );
    assert_eq!(frames[1]["message"], final_message);
    assert!(translator.mirror().partial.is_none());
    assert!(translator.flush_wire().is_none());
    assert_eq!(translator.mirror().entries.len(), 1);
}

#[test]
fn an_unstreamed_assistant_message_end_starts_its_message() {
    let mut translator = translator(CoalesceMode::Coalesced);
    let message = assistant(json!([{ "type": "text", "text": "hi" }]), "stop", 1);
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(message.clone()), None),
    })));
    assert_eq!(types(&frames), ["message_start", "message_end"]);
    assert_eq!(
        frames[0]["assistantMessageEvent"],
        json!({ "type": "start" })
    );
    assert_eq!(frames[0]["message"], message);
}

/// Immediate mode (the json/rpc streams) streams an answer that settled
/// before any partial committed from an empty start to its end, block by
/// block (TS agent loop: start, block start/delta/end, end).
#[test]
fn immediate_mode_streams_an_unstreamed_answer_start_to_end() {
    let mut translator = translator(CoalesceMode::Immediate);
    let message = assistant(
        json!([
            { "type": "thinking", "thinking": "plan" },
            { "type": "text", "text": "hi" },
            { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } },
        ]),
        "toolUse",
        4,
    );
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(message.clone()), None),
    })));
    let last = frames.len() - 1;
    assert_eq!(frames[0]["type"], "message_start");
    assert_eq!(frames[0]["message"]["content"], json!([]));
    assert_eq!(frames[last]["type"], "message_end");
    assert_eq!(frames[last]["message"], message);
    let updates = &frames[1..last];
    assert!(updates
        .iter()
        .all(|frame| frame["type"] == "message_update"));
    assert_eq!(
        stream_kinds(updates),
        [
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_end",
            "toolcall_start",
            "toolcall_end"
        ]
    );
    assert_eq!(updates[1]["assistantMessageEvent"]["delta"], "plan");
    assert_eq!(updates[4]["assistantMessageEvent"]["delta"], "hi");
    assert_eq!(updates[7]["message"]["content"], message["content"]);
    assert!(translator.mirror().partial.is_none());
}

/// Immediate mode streams what the last committed partial missed before
/// the `message_end`: the rest of the text, then the block's end.
#[test]
fn immediate_mode_completes_a_partially_streamed_answer() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 0, "delta": "he" },
    ])));
    let message = assistant(json!([{ "type": "text", "text": "hello" }]), "stop", 9);
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(message.clone()), None),
    })));
    assert_eq!(
        types(&frames),
        ["message_update", "message_update", "message_end"]
    );
    assert_eq!(
        frames[0]["assistantMessageEvent"],
        json!({ "type": "text_delta", "delta": "llo" })
    );
    assert_eq!(
        frames[1]["assistantMessageEvent"],
        json!({ "type": "text_end" })
    );
    assert_eq!(frames[1]["message"]["content"], message["content"]);
    assert_eq!(frames[2]["message"], message);
}

/// A block the partial already holds whole still ends before the
/// `message_end`, once: a block whose end went out does not end again.
#[test]
fn immediate_mode_ends_each_block_once() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "thinking_start", "contentIndex": 0, "block": { "type": "thinking", "thinking": "" } },
        { "type": "thinking_delta", "contentIndex": 0, "delta": "plan" },
        { "type": "block", "contentIndex": 0, "block": { "type": "thinking", "thinking": "plan" } },
        { "type": "text_start", "contentIndex": 1, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 1, "delta": "done" },
    ])));
    let message = assistant(
        json!([{ "type": "thinking", "thinking": "plan" }, { "type": "text", "text": "done" }]),
        "stop",
        9,
    );
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(message.clone()), None),
    })));
    assert_eq!(types(&frames), ["message_update", "message_end"]);
    assert_eq!(
        frames[0]["assistantMessageEvent"],
        json!({ "type": "text_end" })
    );
    assert_eq!(frames[1]["message"], message);
}

/// The test answers' tokenizer (`faux`/`m`: no catalog tokenizer, so
/// `o200k_base`).
fn answer_tokenizer() -> Arc<Tokenizer> {
    Tokenizer::for_model(ModelRef {
        id: "m",
        provider: "faux",
        api: "faux",
    })
}

/// Each frame's `outputTokens`, `None` where it carries none.
fn output_counts(frames: &[Value]) -> Vec<Option<u64>> {
    frames
        .iter()
        .map(|frame| {
            frame
                .get("outputTokens")
                .map(|tokens| tokens.as_u64().unwrap())
        })
        .collect()
}

/// A streaming answer's updates carry its output tokens counted with the
/// model's tokenizer at its first update, its first update with output and
/// each block end; the deltas between, within the recount interval (here
/// never over), carry none.
#[test]
fn message_updates_carry_output_tokens_at_the_first_output_and_block_ends() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.count_interval = Duration::MAX;
    start_streaming(&mut translator);
    let frames = translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 0, "delta": "Hello" },
        { "type": "text_delta", "contentIndex": 0, "delta": ", world" },
        { "type": "block", "contentIndex": 0, "block": { "type": "text", "text": "Hello, world" } },
        { "type": "toolcall_start", "contentIndex": 1,
          "block": { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "" } } },
        { "type": "toolcall_delta", "contentIndex": 1, "path": ["command"], "delta": "ls -la" },
        { "type": "block", "contentIndex": 1,
          "block": { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls -la" } } },
    ])));
    let tokenizer = answer_tokenizer();
    let text = tokenizer.count_text("Hello, world");
    let call = tokenizer.count_fragments(&["bash", r#"{"command":"ls -la"}"#]);
    assert_eq!(
        output_counts(&frames),
        [
            Some(0),
            Some(tokenizer.count_text("Hello")),
            None,
            Some(text),
            None,
            None,
            Some(text + call)
        ]
    );
}

/// Once the recount interval is over (here at once), every delta carries
/// the count of the partial so far.
#[test]
fn a_delta_past_the_recount_interval_carries_the_count() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.count_interval = Duration::ZERO;
    start_streaming(&mut translator);
    let frames = translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 0, "delta": "Hello" },
        { "type": "text_delta", "contentIndex": 0, "delta": ", world" },
    ])));
    let tokenizer = answer_tokenizer();
    assert_eq!(
        output_counts(&frames),
        [
            Some(0),
            Some(tokenizer.count_text("Hello")),
            Some(tokenizer.count_text("Hello, world")),
        ]
    );
}

/// A coalesced update counts when it goes out: the first flush, then not
/// again within the recount interval (here never over), and the message's
/// last update (the flush before its `message_end`) always, over
/// everything merged into it.
#[test]
fn a_coalesced_update_carries_the_count_of_the_partial_it_sends() {
    let mut translator = translator(CoalesceMode::Coalesced);
    translator.count_interval = Duration::MAX;
    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
        { "type": "text_delta", "contentIndex": 0, "delta": "Hello" },
    ])));
    let first = translator.flush_wire().unwrap();
    translator.translate_wire(&update(json!([
        { "type": "text_delta", "contentIndex": 0, "delta": ", world" },
    ])));
    let second = translator.flush_wire().unwrap();
    translator.translate_wire(&update(json!([
        { "type": "text_delta", "contentIndex": 0, "delta": " and" },
        { "type": "text_delta", "contentIndex": 0, "delta": " more" },
    ])));
    let message = assistant(
        json!([{ "type": "text", "text": "Hello, world and more" }]),
        "stop",
        9,
    );
    let end = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(10, "pi.assistant", Some(message), None),
    })));
    assert_eq!(types(&end), ["message_update", "message_end"]);
    let tokenizer = answer_tokenizer();
    assert_eq!(
        output_counts(&[first, second, end[0].clone()]),
        [
            Some(tokenizer.count_text("Hello")),
            None,
            Some(tokenizer.count_text("Hello, world and more")),
        ]
    );
}

#[test]
fn user_messages_go_out_from_their_message_end() {
    let mut translator = translator(CoalesceMode::Immediate);
    let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
    let start =
        translator.translate_wire(&event(json!({ "type": "message_start", "message": user })));
    assert_eq!(start.len(), 0);
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end",
        "entry": entry(4, "pi.user", Some(user.clone()), None),
    })));
    assert_eq!(
        frames,
        [
            json!({ "type": "message_start", "message": user }),
            json!({ "type": "message_end", "message": user }),
        ]
    );
}

/// A run started in the commit that placed its input opens before the
/// input's frames, and its `agent_end` carries the run's messages.
#[test]
fn a_run_opens_before_its_inputs_and_ends_with_its_messages() {
    let mut translator = translator(CoalesceMode::Immediate);
    let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "message_start", "message": user })),
        event(json!({ "type": "message_end", "entry": entry(4, "pi.user", Some(user.clone()), None) })),
        event(json!({ "type": "run_start", "inputs": [4] })),
        event(json!({ "type": "turn_start" })),
    ]);
    assert_eq!(
        types(&frames),
        ["agent_start", "turn_start", "message_start", "message_end"]
    );
    let answer = assistant(json!([{ "type": "text", "text": "hi" }]), "stop", 1);
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "message_end", "entry": entry(5, "pi.assistant", Some(answer.clone()), None) })),
        event(json!({ "type": "turn_end" })),
        event(json!({ "type": "run_end", "inputs": [4] })),
    ]);
    let end = frames.last().unwrap();
    assert_eq!(end["type"], "agent_end");
    assert_eq!(end["messages"], json!([user, answer]));
}

/// A run's end that starts the next run on a queued follow-up lists the
/// placed input ahead of the ending run's `turn_end` / `run_end` (the
/// durable entry order); on the wire the input opens the next run, and
/// the ending run's `agent_end` keeps its own messages.
#[test]
fn a_handover_commit_opens_the_next_run_before_its_placed_input() {
    let mut translator = translator(CoalesceMode::Immediate);
    let first = json!({ "role": "user", "content": "first", "timestamp": 2 });
    translator.translate_batch_wire(&[
        event(json!({ "type": "message_start", "message": first })),
        event(json!({ "type": "message_end", "entry": entry(4, "pi.user", Some(first.clone()), None) })),
        event(json!({ "type": "run_start", "inputs": [1] })),
        event(json!({ "type": "turn_start" })),
    ]);
    let answer = assistant(json!([{ "type": "text", "text": "hi" }]), "stop", 1);
    let follow = json!({ "role": "user", "content": "follow", "timestamp": 6 });
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "message_end", "entry": entry(5, "pi.assistant", Some(answer.clone()), None) })),
        event(json!({ "type": "message_start", "message": follow })),
        event(json!({ "type": "message_end", "entry": entry(6, "pi.user", Some(follow.clone()), None) })),
        event(json!({ "type": "turn_end" })),
        event(json!({ "type": "run_end", "inputs": [1] })),
        event(json!({ "type": "submission", "record": {
            "id": 1, "conversationId": 1, "type": "input", "status": "done", "entry": 4, "answer": 5,
        } })),
        event(json!({ "type": "submission", "record": {
            "id": 2, "conversationId": 1, "type": "input", "status": "placed", "entry": 6,
        } })),
        event(json!({ "type": "inbox_update", "items": [] })),
        event(json!({ "type": "run_start", "inputs": [2] })),
        event(json!({ "type": "turn_start" })),
    ]);
    assert_eq!(
        types(&frames),
        [
            // The unstreamed answer streams start to end (immediate mode).
            "message_start",
            "message_update",
            "message_update",
            "message_update",
            "message_end",
            "turn_end",
            "agent_end",
            "agent_start",
            "turn_start",
            "message_start",
            "message_end",
        ]
    );
    assert_eq!(frames[6]["messages"], json!([first, answer]));
    assert_eq!(frames[10]["message"], follow);
}

/// A legacy input row (a model-less `eukhe.custom` row with `input: true`)
/// shows itself in the input's place: the user entry right after it emits
/// no frames, and `agent_end` carries the row as the run's prompt row.
#[test]
fn an_input_row_shows_in_place_of_its_user_entry() {
    let mut translator = translator(CoalesceMode::Immediate);
    let row = json!({
        "role": "custom", "customType": "sideQuestion", "content": "hello",
        "display": true, "timestamp": 0,
    });
    let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "entry_appended", "entry": entry(
            3, "eukhe.custom", None,
            Some(json!({ "customType": "sideQuestion", "content": "hello", "display": true, "input": true })),
        ) })),
        event(json!({ "type": "message_start", "message": user })),
        event(json!({ "type": "message_end", "entry": entry(4, "pi.user", Some(user), None) })),
    ]);
    assert_eq!(
        frames,
        [
            json!({ "type": "message_start", "message": row }),
            json!({ "type": "message_end", "message": row }),
        ]
    );
    // A later user entry (nothing before it stands for it) shows again.
    let user_two = json!({ "role": "user", "content": "again", "timestamp": 6 });
    let frames = translator.translate_batch_wire(&[event(json!({
        "type": "message_end", "entry": entry(5, "pi.user", Some(user_two.clone()), None)
    }))]);
    assert_eq!(
        frames,
        [
            json!({ "type": "message_start", "message": user_two }),
            json!({ "type": "message_end", "message": user_two }),
        ]
    );
}

/// An input placed as its own `eukhe.custom` entry (the row's content shown,
/// the input's user message as its model) shows once, as the row, and
/// covers no user entry after it.
#[test]
fn an_input_entry_shows_as_its_row_and_covers_no_later_user_entry() {
    let mut translator = translator(CoalesceMode::Immediate);
    let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
    let row = json!({
        "role": "custom", "customType": "sideQuestion", "content": "card",
        "display": true, "timestamp": 2,
    });
    let follow = json!({ "role": "user", "content": "again", "timestamp": 3 });
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "message_start", "message": user })),
        event(json!({ "type": "message_end", "entry": entry(
            3, "eukhe.custom", Some(user),
            Some(json!({ "customType": "sideQuestion", "content": "card", "display": true, "input": true, "origin": { "kind": "user" } })),
        ) })),
        event(json!({ "type": "message_start", "message": follow })),
        event(json!({ "type": "message_end", "entry": entry(4, "pi.user", Some(follow.clone()), None) })),
    ]);
    assert_eq!(
        frames,
        [
            json!({ "type": "message_start", "message": row }),
            json!({ "type": "message_end", "message": row }),
            json!({ "type": "message_start", "message": follow }),
            json!({ "type": "message_end", "message": follow }),
        ]
    );
}

fn tool_update(translator: &mut EventTranslator, fields: &Value) -> Value {
    let mut value =
        json!({ "type": "tool_execution_update", "toolCallId": "c1", "toolName": "bash" });
    for (key, field) in fields.as_object().unwrap() {
        value[key] = field.clone();
    }
    let frames = translator.translate_wire(&event(value));
    assert_eq!(types(&frames), ["tool_execution_update"]);
    frames.into_iter().next().unwrap()
}

fn start_tool(translator: &mut EventTranslator) {
    let frames = translator.translate_wire(&event(json!({
        "type": "tool_execution_start", "toolCallId": "c1", "toolName": "bash",
        "args": { "command": "ls" },
    })));
    assert_eq!(
        frames,
        [json!({
            "type": "tool_execution_start", "toolCallId": "c1", "toolName": "bash",
            "args": { "command": "ls" },
        })]
    );
}

#[test]
fn tool_output_windows_trim_utf16_units_and_append() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    let frame = tool_update(
        &mut translator,
        &json!({ "output": { "set": "héllo 😀 world" } }),
    );
    assert_eq!(
        frame["partialResult"],
        json!({ "content": [{ "type": "text", "text": "héllo 😀 world" }], "details": null })
    );
    assert_eq!(frame["args"], json!({ "command": "ls" }));
    // "héllo " is 6 UTF-16 units.
    let frame = tool_update(&mut translator, &json!({ "output": { "trimStart": 6 } }));
    assert_eq!(frame["partialResult"]["content"][0]["text"], "😀 world");
    // One unit ends inside the surrogate pair: the whole char goes.
    let frame = tool_update(
        &mut translator,
        &json!({ "output": { "trimStart": 1, "append": "!" } }),
    );
    assert_eq!(frame["partialResult"]["content"][0]["text"], " world!");
    assert_eq!(translator.mirror().tool("c1").unwrap().output, " world!");
}

#[test]
fn utf16_front_trim_never_splits_a_char() {
    let mut text = "a😀é".to_owned();
    trim_utf16_front(&mut text, 2);
    assert_eq!(text, "é");
    let mut text = "a😀é".to_owned();
    trim_utf16_front(&mut text, 3);
    assert_eq!(text, "é");
    let mut text = "abc".to_owned();
    trim_utf16_front(&mut text, 10);
    assert_eq!(text, "");
    let mut text = "abc".to_owned();
    trim_utf16_front(&mut text, 0);
    assert_eq!(text, "abc");
}

#[test]
fn a_starting_status_shows_its_message_as_the_loader_note() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    let details = json!({ "status": "starting", "message": "Starting the Python kernel" });
    let frame = tool_update(
        &mut translator,
        &json!({ "output": { "set": "raw" }, "details": details }),
    );
    assert_eq!(
        frame["partialResult"],
        json!({
            "content": [{ "type": "text", "text": "Starting the Python kernel" }],
            "details": details,
        })
    );
    // Removed details (`Some(null)`, which JSON cannot spell) clear the note.
    let frames = translator.translate_wire(&AgentEvent::ToolExecutionUpdate {
        call: ToolEventCall {
            tool_call_id: "c1".to_owned(),
            tool_name: "bash".to_owned(),
            task_id: None,
            parent_tool_call_id: None,
            parent_task_id: None,
        },
        output: None,
        details: Some(JsonValue::Null),
        diagnostics: None,
    });
    let frame = &frames[0];
    assert_eq!(
        frame["partialResult"],
        json!({ "content": [{ "type": "text", "text": "raw" }], "details": null })
    );
}

#[test]
fn tool_end_reports_the_result_entry() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    let result = json!({
        "role": "toolResult", "toolCallId": "c1", "toolName": "bash",
        "content": [{ "type": "text", "text": "out" }], "details": { "exit": 0 },
        "isError": false, "timestamp": 3,
    });
    let frames = translator.translate_wire(&event(json!({
        "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
        "entry": entry(11, "pi.tool-result", Some(result), None),
    })));
    assert_eq!(
        frames,
        [json!({
            "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
            "result": { "content": [{ "type": "text", "text": "out" }], "details": { "exit": 0 } },
            "isError": false,
        })]
    );
    assert_eq!(translator.mirror().tools.len(), 0);
}

#[test]
fn a_faulted_tool_ends_with_its_batch_failure_or_the_bare_fact() {
    let end = json!({ "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash" });
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    let frames = translator.translate_batch_wire(&[
        event(end.clone()),
        event(
            json!({ "type": "task_failed", "taskId": 9, "kind": "pi.tool", "message": "crashed" }),
        ),
    ]);
    assert_eq!(
        frames,
        [json!({
            "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
            "result": { "content": [{ "type": "text", "text": "crashed" }], "details": null },
            "isError": true,
        })]
    );

    // A standalone failure after the tool ended cannot explain the next call.
    translator.translate_wire(&event(json!({
        "type": "task_failed", "taskId": 9, "kind": "pi.tool", "message": "late",
    })));
    start_tool(&mut translator);
    let frames = translator.translate_wire(&event(end));
    assert_eq!(
        frames[0]["result"]["content"][0]["text"],
        "Tool execution ended without a result"
    );
    assert_eq!(frames[0]["isError"], true);
}

/// A nested call (a `codemode` script's `read`) is no model call: its
/// start, update, and end go out as no frames, and its task's failure is
/// not its parent's.
#[test]
fn nested_calls_are_part_of_their_parent_call() {
    let nested = |kind: &str| {
        event(json!({
            "type": kind, "toolCallId": "c1/1", "toolName": "read", "taskId": 12,
            "parentToolCallId": "c1", "parentTaskId": 9, "args": { "path": "a.txt" },
            "output": { "set": "alpha" },
        }))
    };
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    for kind in [
        "tool_execution_start",
        "tool_execution_update",
        "tool_execution_end",
    ] {
        assert_eq!(
            translator.translate_wire(&nested(kind)),
            Vec::<Value>::new()
        );
    }
    assert_eq!(translator.mirror().tools.len(), 1);
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "task_failed", "taskId": 12, "kind": "pi.tool", "message": "nested" })),
        event(json!({ "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash", "taskId": 9 })),
        event(json!({ "type": "task_failed", "taskId": 9, "kind": "pi.tool", "message": "crashed" })),
    ]);
    assert_eq!(
        frames,
        [json!({
            "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
            "result": { "content": [{ "type": "text", "text": "crashed" }], "details": null },
            "isError": true,
        })]
    );
}

#[test]
fn custom_entries_go_out_as_a_message_pair() {
    let mut translator = translator(CoalesceMode::Immediate);
    let display_only = entry(
        5,
        "eukhe.custom",
        None,
        Some(
            json!({ "customType": "compaction_outcome", "content": "done", "display": true,
                     "details": { "success": true } }),
        ),
    );
    let frames = translator.translate_wire(&event(
        json!({ "type": "entry_appended", "entry": display_only }),
    ));
    let message = json!({
        "role": "custom", "customType": "compaction_outcome", "content": "done",
        "display": true, "details": { "success": true }, "timestamp": 0,
    });
    assert_eq!(
        frames,
        [
            json!({ "type": "message_start", "message": message }),
            json!({ "type": "message_end", "message": message }),
        ]
    );

    let user =
        json!({ "role": "user", "content": [{ "type": "text", "text": "ctx" }], "timestamp": 7 });
    let visible = entry(
        6,
        "eukhe.custom",
        Some(user),
        Some(json!({ "customType": "goal_context", "display": false })),
    );
    let frames =
        translator.translate_wire(&event(json!({ "type": "message_end", "entry": visible })));
    assert_eq!(types(&frames), ["message_start", "message_end"]);
    assert_eq!(
        frames[1]["message"],
        json!({
            "role": "custom", "customType": "goal_context",
            "content": [{ "type": "text", "text": "ctx" }], "display": false, "timestamp": 7,
        })
    );
    assert_eq!(translator.mirror().entries.len(), 2);

    // Other display-only entries add no frames.
    let state = entry(
        7,
        "eukhe.custom-state",
        None,
        Some(json!({ "customType": "x" })),
    );
    let frames =
        translator.translate_wire(&event(json!({ "type": "entry_appended", "entry": state })));
    assert_eq!(frames.len(), 0);
}

/// A committed refinement audit row (`eukhe.refinement` custom state)
/// surfaces as `refine_complete` carrying the refinement result.
#[test]
fn a_refinement_audit_row_goes_out_as_refine_complete() {
    let mut translator = translator(CoalesceMode::Immediate);
    let result = json!({
        "summary": "one edit",
        "appliedEdits": [{ "action": "create", "kind": "memory", "id": "m1", "applied": true }],
    });
    let audit = entry(
        8,
        "eukhe.custom-state",
        None,
        Some(json!({ "customType": "eukhe.refinement", "data": result })),
    );
    let frames =
        translator.translate_wire(&event(json!({ "type": "entry_appended", "entry": audit })));
    assert_eq!(
        frames,
        [json!({ "type": "refine_complete", "result": result })]
    );
}

#[test]
fn compaction_end_reports_the_placed_summary() {
    let answer = entry(
        1,
        "pi.assistant",
        Some(assistant(json!([]), "stop", 1234)),
        None,
    );
    let mut translator =
        EventTranslator::new(&snapshot(vec![answer], &json!({})), CoalesceMode::Immediate);
    let frames = translator.translate_wire(&event(json!({
        "type": "compaction_start", "taskId": 7, "reason": "threshold", "blocking": true,
    })));
    assert_eq!(
        frames,
        [json!({ "type": "compaction_start", "reason": "threshold" })]
    );
    assert!(translator.mirror().is_compacting());

    let wrapped = "The conversation history before this point was compacted into the following summary:\n\n<summary>\nSUMMARY\n</summary>";
    let mut summary = entry(
        2,
        "pi.compaction",
        Some(
            json!({ "role": "user", "content": [{ "type": "text", "text": wrapped }], "timestamp": 8 }),
        ),
        Some(json!({
            "reason": "threshold",
            "summary": { "summary": "SUMMARY", "readFiles": [], "modifiedFiles": [] },
        })),
    );
    summary["byTaskId"] = json!(7);
    let frames =
        translator.translate_wire(&event(json!({ "type": "message_end", "entry": summary })));
    assert_eq!(frames.len(), 0);
    let frames = translator.translate_wire(&event(json!({
        "type": "compaction_end", "taskId": 7, "reason": "threshold",
    })));
    assert_eq!(
        frames,
        [json!({
            "type": "compaction_end", "reason": "threshold",
            "result": { "summary": "SUMMARY", "tokensBefore": 1234 }, "aborted": false,
            "willRetry": false,
        })]
    );
    assert!(!translator.mirror().is_compacting());
    assert_eq!(translator.mirror().entries.len(), 2);
}

#[test]
fn a_faulted_compaction_ends_with_its_failure() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.translate_wire(&event(json!({
        "type": "compaction_start", "taskId": 8, "reason": "manual", "blocking": false,
    })));
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "compaction_end", "taskId": 8, "reason": "manual" })),
        event(json!({ "type": "task_failed", "taskId": 8, "kind": "pi.compaction", "message": "boom" })),
    ]);
    assert_eq!(
        frames,
        [json!({
            "type": "compaction_end", "reason": "manual", "aborted": false,
            "willRetry": false, "errorMessage": "boom",
        })]
    );
}

#[test]
fn a_faulted_manual_compaction_ends_in_one_batch() {
    let mut translator = translator(CoalesceMode::Immediate);
    let frames = translator.translate_batch_wire(&[
        event(json!({
            "type": "compaction_start", "taskId": 8, "reason": "manual", "blocking": false,
        })),
        event(json!({ "type": "compaction_end", "taskId": 8, "reason": "manual" })),
        event(json!({ "type": "task_failed", "taskId": 8, "kind": "pi.compaction", "message": "boom" })),
    ]);
    assert_eq!(
        frames,
        [
            json!({ "type": "compaction_start", "reason": "manual" }),
            json!({
                "type": "compaction_end", "reason": "manual", "aborted": false,
                "willRetry": false, "errorMessage": "boom",
            }),
        ]
    );
}

#[test]
fn a_tool_failure_is_consumed_by_its_task_not_another_live_tool() {
    let mut translator = translator(CoalesceMode::Immediate);
    start_tool(&mut translator);
    translator.translate_wire(&event(json!({
        "type": "tool_execution_start", "toolCallId": "c2", "toolName": "bash", "args": {},
    })));

    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash", "taskId": 9 })),
        event(json!({ "type": "task_failed", "taskId": 9, "kind": "pi.tool", "message": "crashed" })),
        event(json!({ "type": "tool_execution_end", "toolCallId": "c2", "toolName": "bash" })),
    ]);
    assert_eq!(
        frames
            .iter()
            .map(|frame| &frame["result"]["content"][0]["text"])
            .collect::<Vec<_>>(),
        ["crashed", "Tool execution ended without a result"]
    );
}

/// An automatic compaction that ends without a summary holds its
/// `compaction_end` until the observer's outcome row: the row's pair goes
/// out first, then the end shaped by the row's outcome (TS
/// `_endCompactionUnsuccessfully`).
#[test]
fn an_unsuccessful_automatic_compaction_ends_after_its_outcome_row() {
    let mut translator = translator(CoalesceMode::Immediate);
    let outcome_row = |id: u64, content: &str, reason: &str, outcome: &str| {
        let row = entry(
            id,
            "eukhe.custom",
            None,
            Some(
                json!({ "customType": "compaction_outcome", "content": content,
                         "display": true, "details": { "reason": reason, "outcome": outcome } }),
            ),
        );
        event(json!({ "type": "entry_appended", "entry": row }))
    };
    for (task, reason) in [(9, "threshold"), (10, "overflow")] {
        translator.translate_wire(&event(json!({
            "type": "compaction_start", "taskId": task, "reason": reason, "blocking": true,
        })));
        let frames = translator.translate_wire(&event(json!({
            "type": "compaction_end", "taskId": task, "reason": reason,
        })));
        assert!(frames.is_empty(), "held for the row: {frames:?}");
    }
    assert!(!translator.mirror().is_compacting());

    let frames = translator.translate_wire(&outcome_row(
        5,
        "Compaction cancelled",
        "overflow",
        "cancelled",
    ));
    assert_eq!(
        types(&frames),
        ["message_start", "message_end", "compaction_end"]
    );
    assert_eq!(
        frames[2],
        json!({ "type": "compaction_end", "reason": "overflow", "aborted": true, "willRetry": false })
    );

    let frames = translator.translate_wire(&outcome_row(
        6,
        "Auto-compaction failed: boom",
        "threshold",
        "failed",
    ));
    assert_eq!(
        frames[2],
        json!({
            "type": "compaction_end", "reason": "threshold", "aborted": false, "willRetry": false,
            "errorMessage": "Auto-compaction failed: boom",
        })
    );

    // With nothing held, a row is its pair alone.
    let frames = translator.translate_wire(&outcome_row(
        7,
        "Auto-compaction skipped: Already compacted",
        "threshold",
        "skipped",
    ));
    assert_eq!(types(&frames), ["message_start", "message_end"]);
}

/// The write submission record that places compaction `task`'s summary.
fn summary_write(task: u64, status: &str) -> Value {
    json!({
        "conversationId": 1, "requestId": summary_request_id(TaskId::from_number(task)),
        "type": "write", "status": status, "id": 4,
    })
}

/// A background compaction that ends while a run is live queues its
/// summary for the run's next boundary: its `compaction_end` waits for
/// that write (an outcome row meanwhile does not take it) and carries the
/// summary it placed.
#[test]
fn a_background_compaction_ends_when_its_queued_summary_lands() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.translate_wire(&event(json!({
        "type": "compaction_start", "taskId": 7, "reason": "threshold", "blocking": false,
    })));
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "compaction_end", "taskId": 7, "reason": "threshold" })),
        event(json!({ "type": "submission", "record": summary_write(7, "queued") })),
    ]);
    assert!(frames.is_empty(), "held for the placement: {frames:?}");
    assert!(!translator.mirror().is_compacting());
    let row = entry(
        8,
        "eukhe.custom",
        None,
        Some(
            json!({ "customType": "compaction_outcome", "content": "Auto-compaction skipped",
                     "display": true, "details": { "reason": "threshold", "outcome": "skipped" } }),
        ),
    );
    let frames =
        translator.translate_wire(&event(json!({ "type": "entry_appended", "entry": row })));
    assert_eq!(types(&frames), ["message_start", "message_end"]);

    // The run's boundary places the summary (the generation's commit).
    let wrapped = "The conversation history before this point was compacted into the following summary:\n\n<summary>\nSUMMARY\n</summary>";
    let mut summary = entry(
        9,
        "pi.compaction",
        Some(
            json!({ "role": "user", "content": [{ "type": "text", "text": wrapped }], "timestamp": 8 }),
        ),
        Some(json!({
            "reason": "threshold",
            "summary": { "summary": "SUMMARY", "readFiles": [], "modifiedFiles": [] },
        })),
    );
    summary["byTaskId"] = json!(3);
    let mut placed = summary_write(7, "done");
    placed["entry"] = json!(9);
    let frames = translator.translate_batch_wire(&[
        event(json!({ "type": "message_end", "entry": summary })),
        event(json!({ "type": "submission", "record": placed })),
    ]);
    assert_eq!(
        frames,
        [json!({
            "type": "compaction_end", "reason": "threshold",
            "result": { "summary": "SUMMARY", "tokensBefore": 0 }, "aborted": false,
            "willRetry": false,
        })]
    );
}

/// A queued summary that went stale behind a later compaction ends its
/// compaction as a skip, like the `compact` command's stale summary.
#[test]
fn a_background_compaction_whose_summary_went_stale_ends_as_a_skip() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.translate_wire(&event(json!({
        "type": "compaction_start", "taskId": 7, "reason": "threshold", "blocking": false,
    })));
    translator.translate_batch_wire(&[
        event(json!({ "type": "compaction_end", "taskId": 7, "reason": "threshold" })),
        event(json!({ "type": "submission", "record": summary_write(7, "queued") })),
    ]);
    let mut stale = summary_write(7, "unanswered");
    stale["reason"] = json!("stale");
    let frames =
        translator.translate_wire(&event(json!({ "type": "submission", "record": stale })));
    assert_eq!(
        frames,
        [json!({
            "type": "compaction_end", "reason": "threshold", "aborted": false,
            "willRetry": false, "errorMessage": "Already compacted", "errorSeverity": "warning",
        })]
    );
}

/// The unsuccessful `compaction_end` of a threshold compaction that lost
/// its summary placement or its outcome row.
fn lost_end() -> Value {
    json!({
        "type": "compaction_end", "reason": "threshold", "aborted": false, "willRetry": false,
    })
}

/// A queued summary outlives the run (an aborted run leaves its writes
/// queued); a write that leaves the inbox with no settlement ends its
/// compaction as unsuccessful, so the end never waits forever.
#[test]
fn a_summary_write_that_leaves_the_inbox_unsettled_ends_its_compaction() {
    let mut translator = translator(CoalesceMode::Immediate);
    translator.translate_wire(&event(json!({ "type": "run_start", "inputs": [3] })));
    translator.translate_wire(&event(json!({
        "type": "compaction_start", "taskId": 7, "reason": "threshold", "blocking": false,
    })));
    let queued = translator.translate_batch_wire(&[
        event(json!({ "type": "compaction_end", "taskId": 7, "reason": "threshold" })),
        event(json!({ "type": "submission", "record": summary_write(7, "queued") })),
        event(json!({ "type": "inbox_update", "items": [{ "id": 4, "mode": "write" }] })),
    ]);
    let run_end = translator.translate_wire(&event(json!({ "type": "run_end", "inputs": [3] })));
    let dropped = translator.translate_wire(&event(json!({ "type": "inbox_update", "items": [] })));
    assert_eq!(
        (queued, run_end, dropped),
        (
            Vec::new(),
            vec![json!({ "type": "agent_end", "messages": [] })],
            vec![lost_end()]
        )
    );
}

/// A snapshot replaces events an outcome row or a write settlement may
/// have been in: it ends the held compactions and the placing ones whose
/// write the snapshot's inbox no longer holds, and keeps the others.
#[test]
fn a_snapshot_ends_the_compactions_whose_end_it_may_have_replaced() {
    let mut translator = translator(CoalesceMode::Immediate);
    for task in [7, 8, 9] {
        translator.translate_wire(&event(json!({
            "type": "compaction_start", "taskId": task, "reason": "threshold", "blocking": false,
        })));
    }
    let mut placing = |task: u64, write: u64| {
        let mut record = summary_write(task, "queued");
        record["id"] = json!(write);
        translator.translate_batch_wire(&[
            event(json!({ "type": "compaction_end", "taskId": task, "reason": "threshold" })),
            event(json!({ "type": "submission", "record": record })),
        ])
    };
    let queued = [placing(7, 4), placing(8, 5)];
    translator.translate_wire(&event(json!({
        "type": "compaction_end", "taskId": 9, "reason": "threshold",
    })));
    let reset = translator.translate_wire(&AgentEvent::Snapshot(snapshot(
        Vec::new(),
        &json!({ "inbox": [{ "id": 5, "mode": "write" }] }),
    )));
    let mut placed = summary_write(8, "done");
    placed["id"] = json!(5);
    placed["entry"] = json!(9);
    let landed =
        translator.translate_wire(&event(json!({ "type": "submission", "record": placed })));
    assert_eq!(
        (queued, reset, types(&landed)),
        (
            [Vec::new(), Vec::new()],
            vec![lost_end(), lost_end()],
            vec!["compaction_end"]
        )
    );
}

#[test]
fn turn_end_carries_a_generation_failure_of_its_turn() {
    let mut translator = translator(CoalesceMode::Immediate);
    assert_eq!(
        translator.translate_wire(&event(json!({ "type": "turn_start" }))),
        [json!({ "type": "turn_start" })]
    );
    let failed = translator.translate_wire(&event(json!({
        "type": "task_failed", "taskId": 4, "kind": "pi.generation", "message": "429",
    })));
    assert_eq!(failed.len(), 0);
    assert_eq!(
        translator.translate_wire(&event(json!({ "type": "turn_end" }))),
        [json!({ "type": "turn_end", "error": "429" })]
    );
    translator.translate_wire(&event(json!({ "type": "turn_start" })));
    assert_eq!(
        translator.translate_wire(&event(json!({ "type": "turn_end" }))),
        [json!({ "type": "turn_end" })]
    );
}

/// A run that fails after its answer's tools ran (the tool round cap)
/// ends that turn with the answer and the failure; an answer that does
/// not call tools carries its own outcome, and the stray error goes.
#[test]
fn turn_end_keeps_a_failure_after_the_answers_tools() {
    let mut translator = translator(CoalesceMode::Immediate);
    let cap = "The run stopped at its tool round cap: 250 rounds (maxToolRounds)";
    let tool_use = assistant(
        json!([{ "type": "toolCall", "id": "c1", "name": "bash", "arguments": {} }]),
        "toolUse",
        1,
    );
    translator.translate_batch_wire(&[
        event(json!({ "type": "turn_start" })),
        event(json!({ "type": "message_end", "entry": entry(5, "pi.assistant", Some(tool_use.clone()), None) })),
        event(json!({ "type": "task_failed", "taskId": 4, "kind": "pi.generation", "message": cap })),
    ]);
    let end = translator.translate_wire(&event(json!({ "type": "turn_end" })));
    assert_eq!(end.last().unwrap()["message"], tool_use);
    assert_eq!(end.last().unwrap()["error"], cap);
    let answer = assistant(json!([{ "type": "text", "text": "hi" }]), "stop", 1);
    translator.translate_batch_wire(&[
        event(json!({ "type": "turn_start" })),
        event(json!({ "type": "message_end", "entry": entry(6, "pi.assistant", Some(answer.clone()), None) })),
        event(json!({ "type": "task_failed", "taskId": 7, "kind": "pi.generation", "message": "late" })),
    ]);
    let end = translator.translate_wire(&event(json!({ "type": "turn_end" })));
    assert_eq!(end.last().unwrap()["message"], answer);
    assert!(end.last().unwrap().get("error").is_none());
}

#[test]
fn run_end_clears_the_live_state() {
    let mut translator = translator(CoalesceMode::Coalesced);
    translator.translate_wire(&event(json!({ "type": "run_start", "inputs": [3] })));
    assert!(translator.mirror().is_streaming());
    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
    ])));
    // Any other frame flushes the parked update first.
    let before = unix_ms(now_ms());
    let frames = translator.translate_wire(&event(json!({
        "type": "tool_execution_start", "toolCallId": "c1", "toolName": "bash", "args": {},
    })));
    let after = unix_ms(now_ms());
    assert_eq!(types(&frames), ["message_update", "tool_execution_start"]);
    assert!(!translator.has_parked());
    // The running tool records when its start arrived.
    let started = translator.mirror().tools[0].started_at_ms;
    assert!(
        started.is_some_and(|at| (before..=after).contains(&at)),
        "{started:?} in {before}..={after}"
    );
    translator.translate_wire(&event(json!({
        "type": "auto_retry_start", "attempt": 1, "at": 8_000.0, "errorMessage": "overloaded",
    })));
    assert_eq!(
        translator.mirror().retry,
        Some(MirrorRetry {
            attempt: 1,
            max_attempts: None,
            retry_at_ms: 8_000,
            error: "overloaded".to_owned(),
        })
    );
    let frames = translator.translate_wire(&event(json!({ "type": "run_end", "inputs": [3] })));
    // The run ended inside the retry episode: it closes failed first.
    assert_eq!(
        frames,
        [
            json!({ "type": "auto_retry_end", "success": false, "attempt": 1,
                    "finalError": "overloaded" }),
            json!({ "type": "agent_end", "messages": [] }),
        ]
    );
    let mirror = translator.mirror();
    assert!(!mirror.is_streaming());
    assert!(mirror.partial.is_none());
    assert_eq!(mirror.tools.len(), 0);
    assert!(mirror.retry.is_none());
    assert!(!translator.has_parked());
}

/// The retry episode on the wire: every start carries the policy budget and
/// what is left of the wait pi-durable scheduled (its committed `at`);
/// pi-durable's per-wait end stays silent, and the episode closes once —
/// recovered on the next settled answer, failed at the turn's end with the
/// final error.
#[test]
fn auto_retry_frames() {
    let policy = RetryPolicySource::new(|| ConversationRetryPolicy {
        enabled: true,
        max_retries: 2,
        base_delay_ms: 50.0,
        max_agent_delay_ms: None,
    });
    let mut translator = translator(CoalesceMode::Immediate).with_retry_policy(policy);
    let failed = |id: u64, error: &str| {
        let mut message = assistant(json!([]), "error", 0);
        message["errorMessage"] = json!(error);
        event(
            json!({ "type": "message_end", "entry": entry(id, "pi.assistant", Some(message), None) }),
        )
    };
    // The second attempt's retry ends a minute from now: the frame carries
    // what is left of that wait.
    let at = now_ms() + 60_000.0;
    let frames = translator.translate_batch_wire(&[
        failed(4, "overloaded"),
        event(json!({
            "type": "auto_retry_start", "attempt": 2, "at": at, "errorMessage": "overloaded",
        })),
    ]);
    let delay = frames[2]["delayMs"].as_u64().expect("delayMs");
    assert!((59_000..=60_000).contains(&delay), "{delay}");
    assert_eq!(
        frames[2],
        json!({ "type": "auto_retry_start", "attempt": 2, "delayMs": delay,
                "errorMessage": "overloaded", "maxAttempts": 2 })
    );
    let frames =
        translator.translate_wire(&event(json!({ "type": "auto_retry_end", "attempt": 2 })));
    assert!(frames.is_empty(), "{frames:?}");
    let answer = assistant(json!([{ "type": "text", "text": "ok" }]), "stop", 1);
    let frames = translator.translate_wire(&event(json!({
        "type": "message_end", "entry": entry(5, "pi.assistant", Some(answer), None),
    })));
    assert_eq!(
        frames.last(),
        Some(&json!({ "type": "auto_retry_end", "success": true, "attempt": 1 }))
    );

    // A second episode that gives up closes at the turn's end.
    translator.translate_batch_wire(&[
        failed(6, "down"),
        event(
            json!({ "type": "auto_retry_start", "attempt": 1, "at": 0.0, "errorMessage": "down" }),
        ),
    ]);
    translator.translate_wire(&failed(7, "still down"));
    let frames = translator.translate_wire(&event(json!({ "type": "turn_end" })));
    assert_eq!(
        frames[0],
        json!({ "type": "auto_retry_end", "success": false, "attempt": 1,
                "finalError": "still down" })
    );
    // The turn_end carries the turn's terminal (failed) assistant message
    // and its (empty) tool results, no separate error.
    assert_eq!(frames[1]["type"], "turn_end");
    assert_eq!(frames[1]["message"]["errorMessage"], "still down");
    assert_eq!(frames[1]["toolResults"], json!([]));
    assert_eq!(frames.len(), 2);
    assert_eq!(retry_delay_ms(2_500.0, 1_000.0), 1_500);
    assert_eq!(retry_delay_ms(1_000.0, 2_500.0), 0);
}

/// A streamed attempt that is retried ends the message it started.
/// The durable runtime commits the attempt's entry with its retry wait and
/// lists the wait first; the wire carries the attempt's `message_end`, then
/// `auto_retry_start`, and no second `message_start` for that attempt.
#[test]
fn a_retried_attempt_ends_its_streamed_message_before_the_retry_starts() {
    for mode in [CoalesceMode::Coalesced, CoalesceMode::Immediate] {
        let mut translator = translator(mode);
        start_streaming(&mut translator);
        translator.translate_wire(&update(json!([
            { "type": "thinking_start", "contentIndex": 0, "block": { "type": "thinking", "thinking": "" } },
            { "type": "thinking_delta", "contentIndex": 0, "delta": "plan" },
        ])));
        // A reply cut at the output limit while still reasoning.
        let cut = assistant(
            json!([{ "type": "thinking", "thinking": "plan" }]),
            "length",
            3,
        );
        let frames = translator.translate_batch_wire(&[
            event(json!({
                "type": "auto_retry_start", "attempt": 1, "at": 0.0, "errorMessage": "cut",
            })),
            event(json!({
                "type": "message_end", "entry": entry(4, "pi.assistant", Some(cut), None),
            })),
        ]);
        // Coalesced: the parked thinking delta; immediate: the block's end.
        assert_eq!(
            types(&frames),
            ["message_update", "message_end", "auto_retry_start"],
            "{mode:?}: {frames:?}"
        );
        assert_eq!(frames[1]["message"]["stopReason"], "length");
        assert_eq!(translator.mirror().partial, None);
        // The retry's answer closes the episode recovered.
        let answer = assistant(json!([{ "type": "text", "text": "ok" }]), "stop", 1);
        let frames = translator.translate_wire(&event(json!({
            "type": "message_end", "entry": entry(5, "pi.assistant", Some(answer), None),
        })));
        assert_eq!(
            frames.last(),
            Some(&json!({ "type": "auto_retry_end", "success": true, "attempt": 1 })),
            "{mode:?}"
        );
    }
}

/// The serving server's prompt progress goes out at once as its own frame,
/// never parked with the coalesced message updates.
#[test]
fn prompt_progress_goes_out_immediately() {
    let mut translator = translator(CoalesceMode::Coalesced);
    start_streaming(&mut translator);
    let progress = eukhe_types::pi_ai::PromptProgress {
        total: 4_096,
        cache: 1_024,
        processed: 2_048,
        time_ms: 350,
    };
    let mut frames = Vec::new();
    translator.provider_event(&ProviderWireEvent::PromptProgress(progress), &mut frames);
    assert_eq!(frames, [SessionEvent::PromptProgress { progress }]);
    assert_eq!(
        wire(&frames),
        [json!({
            "type": "prompt_progress",
            "progress": { "total": 4_096, "cache": 1_024, "processed": 2_048, "timeMs": 350 },
        })]
    );
    assert!(!translator.has_parked());
}

#[test]
fn a_snapshot_seeds_and_replaces_the_mirror() {
    let call = assistant(
        json!([{ "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } }]),
        "toolUse",
        1,
    );
    let seeded = snapshot(
        vec![entry(1, "pi.assistant", Some(call), None)],
        &json!({
            "run": { "inputs": [3] },
            "generation": { "attempt": 2, "retry": { "at": 0.0, "error": "x" } },
            "tools": [
                { "callId": "c1", "name": "bash", "status": "running", "output": "partial",
                  "details": { "status": "running" } },
                { "callId": "c2", "name": "bash", "status": "pending" },
            ],
            "compactions": [{ "taskId": 7, "reason": "overflow", "blocking": true, "attempt": 1 }],
            "inbox": [{ "id": 12, "mode": "steer" }],
        }),
    );
    let mut translator = EventTranslator::new(&seeded, CoalesceMode::Coalesced);
    let mirror = translator.mirror();
    assert!(mirror.is_streaming() && mirror.is_compacting());
    assert_eq!(
        mirror.retry,
        Some(MirrorRetry {
            attempt: 2,
            max_attempts: None,
            retry_at_ms: 0,
            error: "x".to_owned(),
        })
    );
    assert_eq!(
        mirror.tools,
        [RunningTool {
            call_id: "c1".to_owned(),
            name: "bash".to_owned(),
            args: json!({ "command": "ls" }),
            output: "partial".to_owned(),
            details: Some(json!({ "status": "running" })),
            started_at_ms: None,
        }]
    );
    assert_eq!(mirror.inbox.len(), 1);

    start_streaming(&mut translator);
    translator.translate_wire(&update(json!([
        { "type": "text_start", "contentIndex": 0, "block": { "type": "text", "text": "" } },
    ])));
    let frames = translator.translate_wire(&AgentEvent::Snapshot(snapshot(Vec::new(), &json!({}))));
    assert_eq!(frames.len(), 0);
    assert!(!translator.has_parked());
    assert_eq!(
        translator.mirror(),
        &ConversationMirror::from_snapshot(&snapshot(Vec::new(), &json!({})))
    );
}

#[test]
fn bookkeeping_events_update_only_the_mirror() {
    let mut translator = translator(CoalesceMode::Immediate);
    let inbox = translator.translate_wire(&event(json!({
        "type": "inbox_update", "items": [{ "id": 5, "mode": "followUp" }],
    })));
    assert_eq!(inbox.len(), 0);
    assert_eq!(translator.mirror().inbox[0].mode, "followUp");
    let bash = entry(
        3,
        "eukhe.bash",
        Some(json!({ "role": "user", "content": "Ran `ls`", "timestamp": 1 })),
        Some(json!({ "command": "ls", "output": "", "cancelled": false })),
    );
    assert_eq!(
        translator
            .translate_wire(&event(json!({ "type": "message_end", "entry": bash })))
            .len(),
        0
    );
    assert_eq!(
        translator
            .translate_wire(&event(json!({ "type": "deferred_poll", "pollAt": 1.0 })))
            .len(),
        0
    );
    assert_eq!(translator.mirror().entries.len(), 1);
}
