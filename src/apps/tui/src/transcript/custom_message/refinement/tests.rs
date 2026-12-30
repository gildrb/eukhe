use super::*;
use serde_json::json;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(row: &Line) -> String {
  row.iter().map(|s| s.content.as_str()).collect()
}

fn decoded(message: &serde_json::Value) -> Vec<ChatEntry> {
  crate::transcript::custom_message::tests::decoded(message)
}

#[test]
fn refinement_outcome_decodes_header_and_edits() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "refinement_outcome",
      "content": "Refinement complete: add a memory",
      "display": true,
      "details": {
          "refinementId": "refine_1",
          "summary": "add a memory",
          "scope": "local",
          "edits": [
              {
                  "action": "create",
                  "kind": "memory",
                  "id": "mission",
                  "applied": true,
                  "reason": "durable",
                  "title": "Mission",
                  "content": "Keep going",
                  "after": { "id": "mission", "kind": "memory", "title": "Mission", "content": "Keep going", "scope": "local" },
              }
          ],
      },
  }));
  let [ChatEntry::RefinementOutcome(row)] = entries.as_slice() else {
    panic!("refinement row: {entries:?}");
  };
  assert_eq!(row.header, "Harness refined");
  assert_eq!(row.summary, "add a memory");
  assert_eq!(
    row.meta,
    "Harness refined - 1 memory created - Refinement refine_1 - local"
  );
  assert_eq!(row.edits.len(), 1);
  assert_eq!(row.edits[0].label[0].text, "Created");
  assert_eq!(row.edits[0].label[1].text, " local memory `mission`");
  assert_eq!(row.edits[0].reason.as_deref(), Some("durable"));
  // Create edits show their value as added change rows.
  let field = &row.edits[0].fields[0];
  assert_eq!(field.label, "Title");
  assert_eq!(
    field.change.as_ref().unwrap().1,
    vec!["Mission".to_string()]
  );

  let empty = decoded(&json!({
      "role": "custom",
      "customType": "refinement_outcome",
      "content": "Refinement complete: ?",
      "display": true,
      "details": { "refinementId": "x", "summary": "?", "scope": "local", "edits": [] },
  }));
  let [ChatEntry::RefinementOutcome(row)] = empty.as_slice() else {
    panic!("empty-edits refinement row: {empty:?}");
  };
  assert_eq!(row.header, "Harness unchanged - no edits applied");

  // An unknown scope fails the TS envelope check and renders the notice.
  let malformed = decoded(&json!({
      "role": "custom",
      "customType": "refinement_outcome",
      "content": "Refinement complete: ?",
      "display": true,
      "details": { "refinementId": "x", "summary": "?", "scope": "team", "edits": [] },
  }));
  assert_eq!(
    malformed,
    vec![ChatEntry::Status {
      text: "[Malformed refinement outcome message]".to_string(),
      kind: StatusKind::Error,
    }]
  );
}

#[test]
fn refinement_summary_collapses_whitespace_and_clamps() {
  let row = RefinementOutcomeRow {
    header: "Harness refined".to_string(),
    summary: "one   two\n\nthree four five six seven".to_string(),
    meta: String::new(),
    edits: Vec::new(),
  };
  let rows = render_refinement_outcome(&row, Detail::Overview, &theme(), 14);
  // TS `Text(..., 1, 0)` wraps the header at content width 12, so the
  // `* Harness refined` header spans rows[1..3] before the summary.
  assert_eq!(flat(&rows[1]).trim_end(), " * Harness");
  assert_eq!(flat(&rows[2]).trim_end(), " refined");
  assert_eq!(flat(&rows[3]), " one two three");
  assert_eq!(flat(&rows[4]), " four five ...");
  let rows = render_refinement_outcome(&row, Detail::Details, &theme(), 60);
  assert!(rows
    .iter()
    .any(|r| flat(r) == " one two three four five six seven"));
  let rows = render_refinement_outcome(&row, Detail::All, &theme(), 60);
  assert_eq!(
    flat(&rows[2]),
    format!(" {}one   two", crate::transcript::branch::BRANCH_GUTTER)
  );
  // The empty source-line segment renders as an indented blank row,
  // the wrapped content after it.
  assert_eq!(
    flat(&rows[3]),
    crate::transcript::branch::BRANCH_INDENT.to_string()
  );
  assert_eq!(
    flat(&rows[4]),
    format!(
      "{}three four five six seven",
      crate::transcript::branch::BRANCH_INDENT
    )
  );
}
