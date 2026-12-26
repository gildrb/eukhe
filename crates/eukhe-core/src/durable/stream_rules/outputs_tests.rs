use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_text, faux_thinking, faux_tool_call, FauxAssistantMessageOptions,
};
use serde_json::json;

use super::*;

#[test]
fn edit_separates_files_and_keeps_added_rows_from_unfinished_sections() {
  let args = JsonObject::from_iter([(
    "input".into(),
    json!(concat!(
      "*** Begin Patch\r\n[src/a.rs#A1B2]\r\nPUT 1.=2:\r\n+fn main() {\r\n+\r\n",
      "[notes.md#1212]\nPUT >$:\n++ one\n+- two\n[old.rs#BABA]\nCUT 1.=4\n",
      "[src/a.rs#A1B2]\nPUT >2:\n+    run();\n+}\n[next.rs#"
    )),
  )]);
  assert_eq!(
    tool_outputs("edit", &args, Phase::Delta),
    [
      Output {
        scope: "tool:edit".into(),
        path: Some("src/a.rs".into()),
        content: "fn main() {\n\n    run();\n}".into()
      },
      Output {
        scope: "tool:edit".into(),
        path: Some("notes.md".into()),
        content: "+ one\n- two".into()
      },
    ]
  );
}

#[test]
fn history_groups_prose_but_keeps_written_source_apart_from_json() {
  let message = faux_assistant_message(
    vec![
      faux_thinking("first"),
      faux_text("One."),
      faux_tool_call(
        "write",
        JsonObject::from_iter([
          ("filename".into(), json!("./src/mod.rs")),
          ("text".into(), json!("let s = \"abc\";\n")),
          ("i".into(), json!("Writing code")),
        ]),
        Some("a".into()),
      ),
      faux_text("Two."),
      faux_tool_call(
        "search",
        JsonObject::from_iter([
          ("filePaths".into(), json!(["notes.md"])),
          ("pattern".into(), json!("\"abc\"")),
        ]),
        Some("b".into()),
      ),
      faux_thinking("last"),
    ],
    FauxAssistantMessageOptions::default(),
  );
  assert_eq!(
    outputs(&message),
    [
      Output {
        scope: "tool:write".into(),
        path: Some("src/mod.rs".into()),
        content: "let s = \"abc\";\n".into()
      },
      Output {
        scope: "tool:search".into(),
        path: Some("notes.md".into()),
        content: r#"{"filePaths":["notes.md"],"pattern":"\"abc\""}"#.into()
      },
      Output {
        scope: "text".into(),
        path: None,
        content: "One.\n\nTwo.".into()
      },
      Output {
        scope: "thinking".into(),
        path: None,
        content: "first\n\nlast".into()
      },
    ]
  );
}
