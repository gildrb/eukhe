use super::*;
use crate::daemon::rt;

#[test]
fn lifecycle_and_message_events_roundtrip() {
  let assistant = r#"{"role":"assistant","content":[{"type":"text","text":"hi"}],"api":"a","provider":"p","model":"m","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"stop","timestamp":1}"#;
  let result = r#"{"role":"toolResult","toolCallId":"c","toolName":"python","content":[{"type":"text","text":"1"}],"isError":false,"timestamp":2}"#;
  rt::<SessionEvent>(r#"{"type":"agent_start"}"#);
  rt::<SessionEvent>(&format!(
    r#"{{"type":"agent_end","messages":[{assistant}]}}"#
  ));
  rt::<SessionEvent>(r#"{"type":"turn_end","error":"boom"}"#);
  rt::<SessionEvent>(&format!(
    r#"{{"type":"turn_end","message":{assistant},"toolResults":[{result}]}}"#
  ));
  rt::<SessionEvent>(&format!(
    r#"{{"type":"message_start","message":{assistant},"assistantMessageEvent":{{"type":"start"}}}}"#
  ));
  rt::<SessionEvent>(&format!(
    r#"{{"type":"message_update","message":{assistant},"assistantMessageEvent":{{"type":"text_delta","delta":"hi"}}}}"#
  ));
  rt::<SessionEvent>(
    r#"{"type":"message_end","message":{"role":"user","content":"hi","timestamp":1}}"#,
  );
}

#[test]
fn tool_retry_and_compaction_events_roundtrip() {
  rt::<SessionEvent>(
    r#"{"type":"tool_execution_end","toolCallId":"c","toolName":"python","result":{"content":[{"type":"text","text":"1"}],"details":null},"isError":false}"#,
  );
  rt::<SessionEvent>(
    r#"{"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":200,"errorMessage":"e","reason":"backup","backupModel":"p/m"}"#,
  );
  rt::<SessionEvent>(r#"{"type":"auto_retry_start","attempt":1,"delayMs":200,"errorMessage":"e"}"#);
  rt::<SessionEvent>(
    r#"{"type":"compaction_end","reason":"manual","result":{"summary":"s","firstKeptEntryId":"7","tokensBefore":10},"aborted":false,"willRetry":false,"customInstructions":"focus"}"#,
  );
  rt::<SessionEvent>(
    r#"{"type":"compaction_end","reason":"threshold","aborted":false,"willRetry":false,"errorMessage":"skipped","errorSeverity":"warning"}"#,
  );
  rt::<SessionEvent>(
    r#"{"type":"bash_end","exitCode":null,"cancelled":true,"output":"tail","omitted":{"bytes":10,"lines":2,"at":"start"},"artifact":"/tmp/out","transient":true,"runId":"r"}"#,
  );
}

#[test]
fn unknown_effects_update_roundtrips() {
  // `at` is an f64: a fractional value keeps its JSON number form.
  rt::<SessionEvent>(
    r#"{"type":"unknown_effects_update","effects":[{"id":"tool:c1","kind":"tool","what":"bash: make deploy","at":1700000000000.5,"resolution":"ran"},{"id":"job:7","kind":"job","what":"cargo build","at":1700000000001.5}]}"#,
  );
}

#[test]
fn ran_effect_events_roundtrip() {
  let effect = r#"{"id":"e1","key":"s1:c1:0","run":1,"kind":"shellStep","command":"git push","classes":["net"],"agent":"fix-tests","sessionId":"s2","atMs":5}"#;
  rt::<SessionEvent>(&format!(
    r#"{{"type":"ran_effects_update","effects":[{effect}]}}"#
  ));
  rt::<SessionEvent>(&format!(
    r#"{{"type":"run_report","ran":[{effect}],"unknown":[]}}"#
  ));
}

/// `loop_update` carries the whole loop status under `loop`.
#[test]
fn loop_update_roundtrips() {
  rt::<SessionEvent>(
    r#"{"type":"loop_update","loop":{"phase":{"state":"off"},"iteration":0,"prompt":"","failures":0}}"#,
  );
  rt::<SessionEvent>(
    r#"{"type":"loop_update","loop":{"phase":{"state":"judging"},"iteration":2,"remaining":8,"deadlineMs":90000,"condition":{"command":"test -f done","until":true},"prompt":"fix it","failures":1,"lastCheck":{"iteration":1,"evidence":{"kind":"exited","code":1}},"limit":{"kind":"iterations","iterations":10},"startedAtMs":5,"verdict":1,"message":"Loop mode enabled."}}"#,
  );
  rt::<SessionEvent>(
    r#"{"type":"loop_update","loop":{"phase":{"state":"ended","end":"out_of_time"},"iteration":4,"prompt":"fix it","failures":0,"limit":{"kind":"duration","durationMs":600000},"startedAtMs":5}}"#,
  );
}
