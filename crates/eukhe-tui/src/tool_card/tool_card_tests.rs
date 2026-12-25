use super::*;

pub(super) fn theme() -> crate::theme::Theme {
  use crate::theme::{ColorMode, Theme};
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn text_of(line: &Line) -> String {
  line.iter().map(|s| s.content.as_str()).collect()
}

pub(super) fn flat(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| text_of(row).trim_end().to_owned())
    .collect()
}

pub(super) fn tiny_png(width: u32, height: u32) -> String {
  use base64::Engine;
  let mut bytes = vec![0x89, b'P', b'N', b'G'];
  bytes.extend(vec![0u8; 12]); // length + IHDR tag
  bytes.extend(width.to_be_bytes());
  bytes.extend(height.to_be_bytes());
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A card keeps only the details its shell reads: a `read` result's
/// copies of the output (`rendered`, `text`) are dropped, `bash` keeps
/// its status and truncation keys, `edit` its diffs, `python` all.
#[test]
fn a_card_keeps_only_the_details_its_shell_reads() {
  let read = serde_json::json!({ "rendered": "1:a", "text": "a", "path": "f" });
  assert_eq!(card_details("read", Some(&read)), Value::Null);
  let bash = serde_json::json!({
      "version": "bash@1",
      "steps": [{ "command": "ls" }],
      "end": { "kind": "finished", "status": 0 },
      "fullOutputPath": "/tmp/out",
  });
  assert_eq!(
    card_details("bash", Some(&bash)),
    serde_json::json!({
        "end": { "kind": "finished", "status": 0 },
        "fullOutputPath": "/tmp/out",
    })
  );
  let edit = serde_json::json!({ "files": [{ "path": "f", "diff": "+a" }], "rendered": "x" });
  assert_eq!(
    card_details("edit", Some(&edit)),
    serde_json::json!({ "files": [{ "path": "f", "diff": "+a" }] })
  );
  assert_eq!(card_details("python", Some(&read)), read);
  assert_eq!(card_details("bash", None), Value::Null);
}

fn image_result(data: &str, mime: &str) -> Option<ToolResultView> {
  Some(ToolResultView {
    content: vec![
      serde_json::json!({ "type": "text", "text": "done" }),
      serde_json::json!({ "type": "image", "data": data, "mimeType": mime }),
    ],
    details: serde_json::Value::Null,
    is_error: false,
  })
}

#[test]
fn shown_image_rows_render_metadata_without_materializing_the_payload() {
  let payload = format!("{}{}{}", tiny_png(64, 32), "A".repeat(4096), "!".repeat(64));
  let result = image_result(&payload, "image/png");
  let rows = image_rows(result.as_ref(), true, &theme());
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert_eq!(flat, vec!["      [image/png - 64x32]".to_string()]);
  // The render never emits any of the payload's tail bytes.
  assert!(flat.iter().all(|row| !row.contains("AAAA")));
}

#[test]
fn shown_image_rows_render_the_size_placeholder_when_the_header_does_not_parse() {
  // A payload whose dimensions do not parse from the bounded prefix
  // renders its size instead (the honest omission marker).
  let payload = "x".repeat(186_328);
  let result = image_result(&payload, "image/jpeg");
  let rows = image_rows(result.as_ref(), true, &theme());
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert_eq!(
    flat,
    vec!["      [image/jpeg - 182.0KB omitted]".to_string()]
  );
}

#[test]
fn elided_payloads_render_the_size_placeholder_from_the_marker() {
  // The transcript load's elision marker (data emptied, the byte
  // count in elidedBytes): the row renders from the marker alone.
  let result = Some(ToolResultView {
    content: vec![serde_json::json!({
        "type": "image",
        "data": "",
        "mimeType": "image/jpeg",
        "elidedBytes": 186_328
    })],
    details: serde_json::Value::Null,
    is_error: false,
  });
  let rows = image_rows(result.as_ref(), true, &theme());
  let flat: Vec<String> = rows.iter().map(text_of).collect();
  assert_eq!(
    flat,
    vec!["      [image/jpeg - 182.0KB omitted]".to_string()]
  );
}

#[test]
fn hidden_image_text_never_parses_the_payload_or_the_marker() {
  let view = ToolResultView {
    content: vec![serde_json::json!({
        "type": "image",
        "data": tiny_png(64, 32),
        "mimeType": "image/png"
    })],
    ..Default::default()
  };
  assert_eq!(view.text_output(false), "[Image: [image/png]]");

  let elided = ToolResultView {
    content: vec![serde_json::json!({
        "type": "image",
        "data": "",
        "mimeType": "image/jpeg",
        "elidedBytes": 186_328
    })],
    ..Default::default()
  };
  assert_eq!(elided.text_output(false), "[Image: [image/jpeg]]");
}

#[test]
fn non_string_data_blocks_render_no_rows() {
  // A `data: null` image block is not an image row.
  let result = Some(ToolResultView {
    content: vec![serde_json::json!({
        "type": "image",
        "data": null,
        "mimeType": "image/png"
    })],
    details: serde_json::Value::Null,
    is_error: false,
  });
  assert_eq!(image_rows(result.as_ref(), true, &theme()).len(), 0);
  // The elided marker (data: "") stays a real row.
  let elided = Some(ToolResultView {
    content: vec![serde_json::json!({
        "type": "image",
        "data": "",
        "mimeType": "image/png",
        "elidedBytes": 500 * 1024
    })],
    details: serde_json::Value::Null,
    is_error: false,
  });
  assert_eq!(image_rows(elided.as_ref(), true, &theme()).len(), 1);
}

#[test]
fn panel_status_settles_on_error_even_while_partial() {
  let now = std::time::Instant::now();
  let mut card = ToolCallCard {
    name: "bash".into(),
    ..Default::default()
  };
  card.run = crate::tool_card::ToolRun::Streaming {
    started_at: Some(now),
    result: ToolResultView {
      is_error: true,
      ..Default::default()
    },
  };
  assert_eq!(panel_status(&card), Status::Error);
  card.run = crate::tool_card::ToolRun::Settled {
    started_at: Some(now),
    ended_at: now,
    result: ToolResultView {
      is_error: true,
      ..Default::default()
    },
  };
  assert_eq!(panel_status(&card), Status::Error);
  card.run = crate::tool_card::ToolRun::Settled {
    started_at: Some(now),
    ended_at: now,
    result: ToolResultView::default(),
  };
  assert_eq!(panel_status(&card), Status::Done);
  card.run = crate::tool_card::ToolRun::Running {
    started_at: Some(now),
  };
  assert_eq!(panel_status(&card), Status::Running);
  card.run = crate::tool_card::ToolRun::Queued;
  assert_eq!(panel_status(&card), Status::Queued);
}
