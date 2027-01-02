use super::{text, Call, Cause};

#[test]
fn redirect_preserves_call_order_and_distinct_counters() -> Result<(), crate::Error> {
  let calls = [
    Call {
      tool: "search",
      arguments: r#"{"query":"café, thé"}"#,
    },
    Call {
      tool: "read",
      arguments: r#"{"path":"notes.md"}"#,
    },
  ];
  let redirect = Cause::Redirect {
    calls: &calls,
    rounds: 9,
    row: 2,
    cap: 4,
  };
  let note = text(13, &redirect)?;
  let quoted = note.split('`').skip(1).step_by(2);
  assert!(quoted.eq(calls.iter().flat_map(|call| [call.tool, call.arguments])));
  let counts = note
    .split(|c: char| !c.is_ascii_digit())
    .filter(|field| !field.is_empty());
  assert!(counts.eq(["13", "9", "2", "4"]));
  Ok(())
}

#[test]
fn stall_duration_truncates_partial_seconds() -> Result<(), crate::Error> {
  for (idle_ms, seconds) in [(90_999, " 90 s"), (91_000, " 91 s")] {
    let note = text(7, &Cause::Stalled { idle_ms })?;
    assert!(note.contains(seconds), "{note}");
  }
  Ok(())
}
