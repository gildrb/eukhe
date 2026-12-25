use super::*;
use serde_json::json;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn flat(row: &Line) -> String {
  row.iter().map(|s| s.content.as_str()).collect()
}

fn decoded(message: &serde_json::Value) -> Vec<ChatEntry> {
  crate::custom_message::tests::decoded(message)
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
fn refinement_outcome_lines_match_ts() {
  // TS `refinementHeader` across the applied/total matrix.
  let edit = |applied: bool, kind: &str, action: &str| json!({ "action": action, "kind": kind, "id": "e", "applied": applied });
  // Only a fully applied set contributes its kinds and actions.
  let line = |edits: Vec<serde_json::Value>, rollback: bool| {
    let edits: Vec<Edit<'_>> = edits.iter().filter_map(Edit::parse).collect();
    refinement_outcome_line(&edits, rollback.then_some("r"))
  };
  assert_eq!(
    line(
      vec![
        edit(true, "memory", "create"),
        edit(false, "memory", "create")
      ],
      false
    ),
    "Harness partially refined - 1/2 edits applied"
  );
  assert_eq!(line(vec![], false), "Harness unchanged - no edits applied");
  assert_eq!(
    line(
      vec![
        edit(true, "memory", "create"),
        edit(true, "skill", "update")
      ],
      false
    ),
    "Harness refined - 2 edits applied"
  );
  assert_eq!(
    line(vec![edit(true, "skill", "delete")], true),
    "Harness rollback completed - 1 edit applied"
  );
  assert_eq!(
    line(
      vec![edit(true, "skill", "delete"), edit(true, "skill", "delete")],
      true
    ),
    "Harness rollback completed - 2 edits applied"
  );
  // Edits present but none applied: the operation-failed line (TS
  // distinguishes this from the empty-edit "unchanged" line).
  assert_eq!(
    line(vec![edit(false, "memory", "create")], false),
    "Harness refinement failed - 0/1 edits applied"
  );
  assert_eq!(
    line(
      vec![
        edit(false, "memory", "create"),
        edit(false, "memory", "update")
      ],
      true
    ),
    "Harness rollback failed - 0/2 edits applied"
  );
}

#[test]
fn refinement_outcome_collapsed_shape() {
  let row = RefinementOutcomeRow {
    header: "Harness refined".to_string(),
    summary: "add a memory for the mission".to_string(),
    meta: "Harness refined - 1 memory created - Refinement r1 - local".to_string(),
    edits: Vec::new(),
  };
  let rows = render_refinement_outcome(&row, Detail::Overview, &theme(), 60);
  // Blank, diamond header, summary row.
  assert_eq!(rows[0].len(), 0);
  assert_eq!(flat(&rows[1]).trim_end(), " * Harness refined");
  assert_eq!(
    rows[1][1],
    Span::styled(
      "* Harness refined".to_string(),
      theme().fg_style(ThemeColor::RefinementHeader)
    )
  );
  assert_eq!(flat(&rows[2]), " add a memory for the mission");
  // TS `EventSummary` colors the inset space inside the summary
  // span (the space is part of the styled text): one styled span.
  assert_eq!(
    rows[2],
    vec![Span::styled(
      " add a memory for the mission".to_string(),
      theme().fg_style(ThemeColor::RefinementSummary)
    )]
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
    format!(" {}one   two", crate::branch::BRANCH_GUTTER)
  );
  // The empty source-line segment renders as an indented blank row,
  // the wrapped content after it.
  assert_eq!(flat(&rows[3]), crate::branch::BRANCH_INDENT.to_string());
  assert_eq!(
    flat(&rows[4]),
    format!("{}three four five six seven", crate::branch::BRANCH_INDENT)
  );
}

#[test]
fn refinement_expanded_shows_meta_and_edits() {
  let row = RefinementOutcomeRow {
    header: "Harness refined".to_string(),
    summary: "add a memory".to_string(),
    meta: "Harness refined - 1 memory created - Refinement r1 - local".to_string(),
    edits: vec![RefinementEditRow {
      label: vec![
        LabelPart {
          text: "Created".to_string(),
          color: Some(ThemeColor::Success),
        },
        LabelPart {
          text: " local memory `mission`".to_string(),
          color: None,
        },
      ],
      reason: Some("durable".to_string()),
      fields: vec![
        EditField {
          label: "Title".to_string(),
          value: Vec::new(),
          change: Some((vec![], vec!["Mission".to_string()])),
        },
        EditField {
          label: "Description".to_string(),
          value: vec!["Keep going".to_string()],
          change: None,
        },
      ],
    }],
  };
  let rows = render_refinement_outcome(&row, Detail::All, &theme(), 80);
  let text: Vec<String> = rows
    .iter()
    .map(|r| flat(r).trim_end().to_string())
    .collect();
  let meta = text
    .iter()
    .position(|r| {
      r.trim() == "Harness refined - 1 memory created - Refinement r1 - local"
        && r.starts_with(crate::branch::BRANCH_INDENT)
    })
    .expect("meta row");
  let label = text
    .iter()
    .position(|r| {
      r.strip_prefix(&format!(" {}", crate::branch::BRANCH_GUTTER))
        .is_some_and(|rest| rest == "Created local memory `mission`")
    })
    .expect("edit label");
  let field_label = text
    .iter()
    .position(|r| r.trim() == "Title" && r.starts_with(crate::branch::BRANCH_INDENT))
    .expect("field label");
  let added = text
    .iter()
    .position(|r| r.contains(" + Mission"))
    .expect("+ added row");
  assert!(
    text[added].starts_with(crate::branch::BRANCH_INDENT),
    "the diff block sits on the continuation indent: {:?}",
    text[added]
  );
  let value = text
    .iter()
    .position(|r| r.trim() == "Keep going" && r.starts_with(crate::branch::BRANCH_INDENT))
    .expect("value row");
  let reason = text
    .iter()
    .position(|r| r.trim() == "Reason: durable" && r.starts_with(crate::branch::BRANCH_INDENT))
    .expect("reason row");
  assert!(meta < label && label < field_label && field_label < added);
  assert!(added < value && value < reason);
}
