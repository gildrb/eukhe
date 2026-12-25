use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// The number of a schema's intent parameter `i` (`Tl.intent`).
pub const INTENT: u64 = 0;

/// A tool schema as numbers: its parameters, in order, and its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
  pub params: Vec<u64>,
  pub version: u64,
}

/// The schema the harness sends for a tool that declares `declared`
/// (`Tl.build`).
#[must_use]
pub fn build(declared: &Schema) -> Schema {
  let mut request = question(0, &declared.params, declared.version);
  Entry::ToolSurface.evaluate(&mut request, |reader| {
    Ok(Schema {
      params: read_nats(reader)?,
      version: reader.nat()?,
    })
  })
}

/// The dynamic tools (as the model keeps them) after `tool` joins
/// (`Tl.step` of `Join`).
#[must_use]
pub fn join(dynamic: &[u64], tool: u64) -> Vec<u64> {
  Entry::ToolSurface.evaluate(&mut question(1, dynamic, tool), read_nats)
}

/// The dynamic tools after `tool` quits (`Tl.step` of `Quit`).
#[must_use]
pub fn quit(dynamic: &[u64], tool: u64) -> Vec<u64> {
  Entry::ToolSurface.evaluate(&mut question(2, dynamic, tool), read_nats)
}

/// Whether a call through `dyn` reaches `tool` (`Tl.dyn_call`).
#[must_use]
pub fn reaches(dynamic: &[u64], tool: u64) -> bool {
  Entry::ToolSurface.evaluate(&mut question(3, dynamic, tool), crate::wire::read_bool)
}

fn question(tag: u32, values: &[u64], last: u64) -> Writer {
  let mut request = Writer::new();
  request.tag(tag).count(values.len());
  for &value in values {
    request.nat(value);
  }
  request.nat(last);
  request
}

fn read_nats(reader: &mut Reader<'_>) -> Result<Vec<u64>, WireError> {
  reader.list(Reader::nat)
}

#[cfg(test)]
#[path = "tool_surface_tests.rs"]
mod tests;
