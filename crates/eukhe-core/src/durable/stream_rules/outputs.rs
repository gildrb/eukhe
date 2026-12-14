//! The same rule inputs for assistant history and live tool calls.

use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, JsonObject, JsonValue};

use crate::durable::documents::{EDIT_ALIASES, EDIT_TOOL_NAME, PATH_ALIASES, WRITE_ALIASES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Output {
    pub(super) scope: String,
    pub(super) path: Option<String>,
    pub(super) content: String,
}

impl Output {
    /// Where this output came from, as an interruption names it: a prose stream, or the tool
    /// call it came from with the path it touched.
    pub(super) fn origin(&self) -> String {
        match self.path.as_deref() {
            Some(path) => format!("{} on {path}", self.scope),
            None => self.scope.clone(),
        }
    }
}

/// One output per tool call (per target for edits), then one per prose stream.
pub(super) fn outputs(message: &AssistantMessage) -> Vec<Output> {
    let mut result = Vec::new();
    let mut text = None;
    let mut thinking = None;
    for block in &message.content {
        let (stream, chunk): (&mut Option<String>, &str) = match block {
            AssistantContentBlock::Text(block) => (&mut text, &block.text),
            AssistantContentBlock::Thinking(block) => (&mut thinking, &block.thinking),
            AssistantContentBlock::ToolCall(call) => {
                result.extend(tool_outputs(&call.name, &call.arguments));
                continue;
            }
        };
        if let Some(content) = stream {
            content.push_str("\n\n");
            content.push_str(chunk);
        } else {
            *stream = Some(chunk.to_owned());
        }
    }
    for (scope, stream) in [("text", text), ("thinking", thinking)] {
        if let Some(content) = stream.filter(|s| !s.trim().is_empty()) {
            result.push(Output {
                scope: scope.to_owned(),
                path: None,
                content,
            });
        }
    }
    result
}

/// Read aliases too: streamed and recorded arguments precede tool validation.
fn argument<'a>(args: &'a JsonObject, key: &str, aliases: &[&str]) -> Option<&'a str> {
    args.get(key)
        .or_else(|| aliases.iter().find_map(|alias| args.get(*alias)))
        .and_then(JsonValue::as_str)
}

fn argument_path(args: &JsonObject) -> Option<&str> {
    args.iter().find_map(|(key, value)| {
        let key = key.as_bytes();
        if key
            .last_chunk::<4>()
            .is_some_and(|s| s.eq_ignore_ascii_case(b"path"))
        {
            return value.as_str().map(str::trim).filter(|s| !s.is_empty());
        }
        if key
            .last_chunk::<5>()
            .is_some_and(|s| s.eq_ignore_ascii_case(b"paths"))
        {
            return value
                .as_array()?
                .iter()
                .filter_map(JsonValue::as_str)
                .map(str::trim)
                .find(|s| !s.is_empty());
        }
        None
    })
}

fn normalized(mut path: String) -> String {
    if path.contains('\\') {
        path = path.replace('\\', "/");
    }
    if path.starts_with("./") {
        path.drain(..2);
    }
    path
}

pub(super) fn tool_outputs(name: &str, arguments: &JsonObject) -> Vec<Output> {
    if name == EDIT_TOOL_NAME {
        let Some(input) = argument(arguments, "input", EDIT_ALIASES) else {
            return Vec::new();
        };
        return eukhe_docs::section_digests(input)
            .into_iter()
            .map(|(path, content)| Output {
                scope: format!("tool:{name}"),
                path: Some(normalized(path)),
                content,
            })
            .collect();
    }
    let (path, content) = if name == "write" {
        let Some(content) = argument(arguments, "content", WRITE_ALIASES) else {
            return Vec::new();
        };
        (
            argument(arguments, "path", PATH_ALIASES),
            content.to_owned(),
        )
    } else {
        (
            argument_path(arguments),
            serde_json::to_string(arguments).expect("JSON objects have string keys"),
        )
    };
    vec![Output {
        scope: format!("tool:{name}"),
        path: path.map(|s| normalized(s.trim().to_owned())),
        content,
    }]
}

#[cfg(test)]
mod tests {
    use eukhe_ai::providers::faux::{
        faux_assistant_message, faux_text, faux_thinking, faux_tool_call,
        FauxAssistantMessageOptions,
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
            tool_outputs("edit", &args),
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
}
