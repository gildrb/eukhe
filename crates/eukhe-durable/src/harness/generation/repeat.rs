use std::borrow::Borrow;
use std::fmt::Write as _;
use std::num::NonZeroU32;

use eukhe_types::pi_ai::{JsonObject, JsonValue, Message, ToolCall, UserContentBlock};

const INTENT: &str = "i";

pub(crate) fn canonical_arguments(arguments: &JsonObject) -> String {
  let mut out = String::new();
  write_object(
    arguments,
    arguments
      .keys()
      .map(String::as_str)
      .filter(|key| *key != INTENT)
      .collect(),
    &mut out,
  );
  out
}

fn write_object(object: &JsonObject, mut keys: Vec<&str>, out: &mut String) {
  keys.sort_unstable();
  out.push('{');
  for (index, key) in keys.into_iter().enumerate() {
    if index > 0 {
      out.push(',');
    }
    let _ = write!(out, "{}:", JsonValue::String(key.to_owned()));
    write_canonical(&object[key], out);
  }
  out.push('}');
}

fn write_canonical(value: &JsonValue, out: &mut String) {
  match value {
    JsonValue::Object(object) => {
      write_object(object, object.keys().map(String::as_str).collect(), out);
    }
    JsonValue::Array(items) => {
      out.push('[');
      for (index, item) in items.iter().enumerate() {
        if index > 0 {
          out.push(',');
        }
        write_canonical(item, out);
      }
      out.push(']');
    }
    JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_) | JsonValue::String(_) => {
      let _ = write!(out, "{value}");
    }
  }
}

fn call_set<'a>(calls: impl Iterator<Item = &'a ToolCall>) -> Vec<(&'a str, String)> {
  let mut set: Vec<(&str, String)> = calls
    .map(|call| (call.name.as_str(), canonical_arguments(&call.arguments)))
    .collect();
  set.sort();
  set
}

type Round<'a> = (Vec<(&'a str, String)>, Vec<(&'a [UserContentBlock], bool)>);

pub(crate) fn rounds_in_a_row<M: Borrow<Message>>(
  messages: &[M],
  calls: &[ToolCall],
) -> NonZeroU32 {
  let set = call_set(calls.iter());
  let mut last: Option<Round<'_>> = None;
  let mut results = Vec::new();
  let mut rounds = NonZeroU32::MIN;
  for message in messages.iter().rev() {
    match message.borrow() {
      Message::System(_) => {}
      Message::User(_) => break,
      Message::ToolResult(result) => {
        results.push((result.content.as_slice(), result.is_error));
      }
      Message::Assistant(reply) => {
        results.reverse();
        let round = (call_set(reply.tool_calls()), std::mem::take(&mut results));
        let same = !round.0.is_empty()
          && if let Some(last) = &last {
            round == *last
          } else {
            round.0 == set
          };
        if !same {
          break;
        }
        rounds = rounds.saturating_add(1);
        last.get_or_insert(round);
      }
    }
  }
  rounds
}

#[cfg(test)]
#[path = "repeat_tests.rs"]
mod tests;
