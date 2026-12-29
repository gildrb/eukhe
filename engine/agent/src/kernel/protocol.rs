use serde_json::{json, Value};

pub const REPL_PROTOCOL_VERSION: u64 = 3;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
  Execute {
    code: String,
  },
  Interrupt,
  HostReply {
    data: Value,
  },
  Snapshot {
    path: String,
    manifest_path: String,
    max_bytes: u64,
    max_variable_bytes: u64,
    prune_oversized: bool,
  },
  Restore {
    path: String,
    max_bytes: u64,
    max_variable_bytes: u64,
  },
  ListNames,
  McpStatus {
    servers: Vec<String>,
    timeout_ms: u64,
  },
  Call {
    module: String,
    function: String,
    args: Value,
    timeout_ms: u64,
  },
  Shutdown,
}

impl Request {
  #[must_use]
  pub fn type_name(&self) -> &'static str {
    match self {
      Request::Execute { .. } => "execute",
      Request::Interrupt => "interrupt",
      Request::HostReply { .. } => "host_reply",
      Request::Snapshot { .. } => "snapshot",
      Request::Restore { .. } => "restore",
      Request::ListNames => "list_names",
      Request::McpStatus { .. } => "mcp_status",
      Request::Call { .. } => "call",
      Request::Shutdown => "shutdown",
    }
  }

  #[must_use]
  pub fn to_json(&self) -> Value {
    json!(self)
  }

  pub(super) fn line(&self, id: &str) -> serde_json::Result<Vec<u8>> {
    #[derive(serde::Serialize)]
    struct Frame<'a> {
      #[serde(flatten)]
      request: &'a Request,
      id: &'a str,
    }

    let mut line = serde_json::to_vec(&Frame { request: self, id })?;
    line.push(b'\n');
    Ok(line)
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
  Ready {
    protocol: i64,
  },
  Stdout {
    id: Option<String>,
    text: String,
  },
  Stderr {
    id: Option<String>,
    text: String,
  },
  Result {
    id: String,
    text: String,
  },
  Display {
    id: Option<String>,
    data: Value,
  },
  HostRequest {
    id: String,
    data: Value,
    origin: RequestOrigin,
  },
  Error {
    id: Option<String>,
    ename: String,
    evalue: String,
    traceback: Vec<String>,
  },
  Done {
    id: String,
    fields: Value,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestOrigin {
  Unstated,
  Cell(Option<String>),
}

impl Event {
  #[must_use]
  pub fn kind(&self) -> &'static str {
    match self {
      Event::Ready { .. } => "ready",
      Event::Stdout { .. } => "stdout",
      Event::Stderr { .. } => "stderr",
      Event::Result { .. } => "result",
      Event::Display { .. } => "display",
      Event::HostRequest { .. } => "host_request",
      Event::Error { .. } => "error",
      Event::Done { .. } => "done",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolLineError {
  #[error("unparseable protocol line: {line}")]
  Unparseable { line: String },
  #[error("non-object protocol line: {line}")]
  NonObject { line: String },
  #[error("unknown protocol event: {line}")]
  UnknownEvent { line: String },
  #[error("result frame without id: {line}")]
  ResultWithoutId { line: String },
  #[error("host_request frame without id: {line}")]
  HostRequestWithoutId { line: String },
  #[error("done frame without id: {line}")]
  DoneWithoutId { line: String },
}

/// # Errors
pub fn parse_event(line: &str) -> Result<Event, ProtocolLineError> {
  let clipped = || clip(line).to_owned();
  let mut value: Value =
    serde_json::from_str(line).map_err(|_| ProtocolLineError::Unparseable { line: clipped() })?;
  let Some(map) = value.as_object_mut() else {
    return Err(ProtocolLineError::NonObject { line: clipped() });
  };
  match map.get("event").and_then(Value::as_str) {
    Some("ready") => Ok(Event::Ready {
      protocol: map.get("protocol").and_then(Value::as_i64).unwrap_or(-1),
    }),
    Some("stdout") => Ok(Event::Stdout {
      id: map.get_mut("id").and_then(take_string),
      text: map
        .get_mut("text")
        .and_then(take_string)
        .unwrap_or_default(),
    }),
    Some("stderr") => Ok(Event::Stderr {
      id: map.get_mut("id").and_then(take_string),
      text: map
        .get_mut("text")
        .and_then(take_string)
        .unwrap_or_default(),
    }),
    Some("result") => {
      let Some(id) = map.get_mut("id").and_then(take_string) else {
        return Err(::core::convert::Into::into(
          ProtocolLineError::ResultWithoutId { line: clipped() },
        ));
      };
      Ok(Event::Result {
        id,
        text: map
          .get_mut("text")
          .and_then(take_string)
          .unwrap_or_default(),
      })
    }
    Some("display") => Ok(Event::Display {
      id: map.get_mut("id").and_then(take_string),
      data: map.remove("data").unwrap_or(Value::Null),
    }),
    Some("host_request") => {
      let Some(id) = map.get_mut("id").and_then(take_string) else {
        return Err(::core::convert::Into::into(
          ProtocolLineError::HostRequestWithoutId { line: clipped() },
        ));
      };
      let data = map.remove("data").unwrap_or(Value::Null);
      let origin = map.get_mut("cell").map_or(RequestOrigin::Unstated, |cell| {
        RequestOrigin::Cell(take_string(cell))
      });
      Ok(Event::HostRequest { id, data, origin })
    }
    Some("error") => Ok(Event::Error {
      id: map.get_mut("id").and_then(take_string),
      ename: map
        .get_mut("ename")
        .and_then(take_string)
        .unwrap_or_else(|| "Error".to_owned()),
      evalue: map
        .get_mut("evalue")
        .and_then(take_string)
        .unwrap_or_default(),
      traceback: if let Some(Value::Array(values)) = map.get_mut("traceback") {
        values.iter_mut().filter_map(take_string).collect()
      } else {
        Vec::new()
      },
    }),
    Some("done") => {
      let Some(id) = map.get("id").and_then(Value::as_str).map(str::to_owned) else {
        return Err(::core::convert::Into::into(
          ProtocolLineError::DoneWithoutId { line: clipped() },
        ));
      };
      Ok(Event::Done { id, fields: value })
    }
    None | Some(_) => Err(ProtocolLineError::UnknownEvent { line: clipped() }),
  }
}

fn take_string(value: &mut Value) -> Option<String> {
  let Value::String(value) = value else {
    return None;
  };
  Some(std::mem::take(value))
}

fn clip(line: &str) -> &str {
  line
    .char_indices()
    .nth(200)
    .map(|(i, _)| i)
    .map_or(line, |i| &line[..i])
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
