use serde_json::json;

use super::render;
use crate::theme::{ColorMode, Theme};
use crate::tool_card::{ToolCallCard, ToolResultView};

fn text(card: &ToolCallCard) -> Vec<String> {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  render(card, 0, &theme, 70)
    .iter()
    .map(|row| {
      row
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
        .trim_end()
        .to_string()
    })
    .collect()
}

#[test]
fn a_forward_card_shows_the_users_words_and_the_note_at_every_detail() {
  let card = ToolCallCard {
    id: "c1".to_string(),
    name: crate::tool_card::ToolName::WorkerForward,
    args: json!({"kind": "redirect", "note": "stop the refactor"}),
    run: crate::tool_card::ToolRun::Settled {
      started_at: None,
      ended_at: std::time::Instant::now(),
      result: ToolResultView {
        content: vec![json!({"type": "text", "text": "forwarded"})],
        details: json!({
            "deliveryKind": "redirect",
            "userMessages": ["actually, keep the old API"],
            "note": "stop the refactor",
            "worker": "worker",
        }),
        is_error: false,
      },
    },
  };
  let rows = text(&card);
  assert_eq!(rows.len(), 4, "{rows:?}");
  assert!(
    rows[0].contains("worker_forward  redirect -> worker"),
    "{rows:?}"
  );
  assert!(rows[1].ends_with("actually, keep the old API"), "{rows:?}");
  assert!(
    rows[3].ends_with("[note from main] stop the refactor"),
    "{rows:?}"
  );
}
