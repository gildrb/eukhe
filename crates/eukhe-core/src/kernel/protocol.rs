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
      let id = map
        .get_mut("id")
        .and_then(take_string)
        .ok_or_else(|| ProtocolLineError::ResultWithoutId { line: clipped() })?;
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
      let id = map
        .get_mut("id")
        .and_then(take_string)
        .ok_or_else(|| ProtocolLineError::HostRequestWithoutId { line: clipped() })?;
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
      let id = map
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ProtocolLineError::DoneWithoutId { line: clipped() })?;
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
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn parses_ready() {
    let e = parse_event(r#"{"event":"ready","protocol":3,"python":"3.11.16"}"#).unwrap();
    let Event::Ready { protocol } = e else {
      panic!("{e:?}");
    };
    assert_eq!(protocol, 3);
  }

  #[test]
  fn done_without_id_is_invalid() {
    assert!(parse_event(r#"{"event":"done","status":"ok"}"#).is_err());
  }

  #[test]
  fn host_request_requires_id() {
    assert!(parse_event(r#"{"event":"host_request","data":{}}"#).is_err());
  }

  #[test]
  fn unknown_kind_is_invalid() {
    assert!(parse_event(r#"{"event":"mystery"}"#).is_err());
    assert!(parse_event("not json").is_err());
    assert!(parse_event("[1,2,3]").is_err());
  }

  #[test]
  fn parses_done_with_fields() {
    let e =
      parse_event(r#"{"event":"done","id":"abc","status":"ok","saved":["x"],"bytes":12}"#).unwrap();
    let Event::Done { id, fields } = e else {
      panic!("{e:?}");
    };
    assert_eq!(id, "abc");
    assert_eq!(fields["saved"][0], "x");
  }

  #[test]
  fn request_json_round_trip() {
    let req = Request::Snapshot {
      path: "/tmp/s.dill".into(),
      manifest_path: "/tmp/s.json".into(),
      max_bytes: 1,
      max_variable_bytes: 2,
      prune_oversized: true,
    };
    let v = req.to_json();
    assert_eq!(v["type"], "snapshot");
    assert_eq!(v["prune_oversized"], true);
  }

  #[test]
  fn parses_every_event_kind_verbatim() {
    assert_eq!(
      parse_event(r#"{"event":"ready","protocol":3,"python":"3.13.11"}"#).unwrap(),
      Event::Ready { protocol: 3 }
    );
    assert_eq!(
      parse_event(r#"{"event":"ready"}"#).unwrap(),
      Event::Ready { protocol: -1 }
    );
    assert_eq!(
      parse_event(r#"{"event":"stdout","id":"c1","text":"out"}"#).unwrap(),
      Event::Stdout {
        id: Some("c1".into()),
        text: "out".into()
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"stdout","id":null,"text":"raw 🌸"}"#).unwrap(),
      Event::Stdout {
        id: None,
        text: "raw 🌸".into()
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"stderr","text":"err"}"#).unwrap(),
      Event::Stderr {
        id: None,
        text: "err".into()
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"stderr","id":"c1","text":null}"#).unwrap(),
      Event::Stderr {
        id: Some("c1".into()),
        text: String::new()
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"result","id":"c1","text":"42"}"#).unwrap(),
      Event::Result {
        id: "c1".into(),
        text: "42".into()
      }
    );
    assert_eq!(
            parse_event(
                r#"{"event":"error","id":"c1","ename":"KeyboardInterrupt","evalue":"in cell","traceback":["a","b"]}"#
            )
            .unwrap(),
            Event::Error {
                id: Some("c1".into()),
                ename: "KeyboardInterrupt".into(),
                evalue: "in cell".into(),
                traceback: vec!["a".into(), "b".into()],
            }
        );
    assert_eq!(
      parse_event(r#"{"event":"error"}"#).unwrap(),
      Event::Error {
        id: None,
        ename: "Error".into(),
        evalue: String::new(),
        traceback: Vec::new(),
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"done","id":"c1","status":"ok","saved":["x"],"bytes":12}"#).unwrap(),
      Event::Done {
        id: "c1".into(),
        fields: json!({"event":"done","id":"c1","status":"ok","saved":["x"],"bytes":12}),
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"done","id":"c1","status":"ok","data":{"keep":1}}"#).unwrap(),
      Event::Done {
        id: "c1".into(),
        fields: json!({"event":"done","id":"c1","status":"ok","data":{"keep":1}}),
      }
    );
  }

  #[test]
  fn display_and_host_request_data_move_verbatim() {
    assert_eq!(
      parse_event(r#"{"event":"display","id":"c1"}"#).unwrap(),
      Event::Display {
        id: Some("c1".into()),
        data: Value::Null
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"display","id":"c1","data":null}"#).unwrap(),
      Event::Display {
        id: Some("c1".into()),
        data: Value::Null
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"display","id":null,"data":"scalar"}"#).unwrap(),
      Event::Display {
        id: None,
        data: json!("scalar")
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"display","id":null,"data":[1,2,3]}"#).unwrap(),
      Event::Display {
        id: None,
        data: json!([1, 2, 3])
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"display","id":null,"data":123}"#).unwrap(),
      Event::Display {
        id: None,
        data: json!(123)
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"host_request","id":"hr1"}"#).unwrap(),
      Event::HostRequest {
        id: "hr1".into(),
        data: Value::Null,
        origin: RequestOrigin::Unstated,
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"host_request","id":"hr1","data":{"reason":"agent_message.send"}}"#)
        .unwrap(),
      Event::HostRequest {
        id: "hr1".into(),
        data: json!({"reason": "agent_message.send"}),
        origin: RequestOrigin::Unstated,
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"host_request","id":"hr1","cell":"c1","data":{}}"#).unwrap(),
      Event::HostRequest {
        id: "hr1".into(),
        data: json!({}),
        origin: RequestOrigin::Cell(Some("c1".into())),
      }
    );
    assert_eq!(
      parse_event(r#"{"event":"host_request","id":"hr1","cell":null,"data":{}}"#).unwrap(),
      Event::HostRequest {
        id: "hr1".into(),
        data: json!({}),
        origin: RequestOrigin::Cell(None),
      }
    );
  }

  #[test]
  fn moved_data_serializes_byte_identically() {
    let event = parse_event(
            r#"{"event":"display","id":"c1","data":{"application/vnd.eukhe.attachment+json":{"name":"a.png","data":"aGk="}}}"#,
        )
        .unwrap();
    let Event::Display { data, .. } = &event else {
      panic!("display frame parsed to {event:?}");
    };
    assert_eq!(
      serde_json::to_string(data).unwrap(),
      r#"{"application/vnd.eukhe.attachment+json":{"name":"a.png","data":"aGk="}}"#
    );
    let event = parse_event(
            r#"{"event":"host_request","id":"hr1","data":{"reason":"agent_message.send","target":{"activeSessionId":"a","sessionId":"s"}}}"#,
        )
        .unwrap();
    let Event::HostRequest { data, .. } = &event else {
      panic!("host_request frame parsed to {event:?}");
    };
    assert_eq!(
      serde_json::to_string(data).unwrap(),
      r#"{"reason":"agent_message.send","target":{"activeSessionId":"a","sessionId":"s"}}"#
    );
  }

  #[test]
  fn invalid_frames_report_exact_reasons() {
    assert_eq!(
      parse_event("not json").unwrap_err().to_string(),
      "unparseable protocol line: not json"
    );
    assert_eq!(
      parse_event("[1,2,3]").unwrap_err().to_string(),
      "non-object protocol line: [1,2,3]"
    );
    assert_eq!(
      parse_event(r#"{"event":"mystery"}"#)
        .unwrap_err()
        .to_string(),
      r#"unknown protocol event: {"event":"mystery"}"#
    );
    assert_eq!(
      parse_event(r#"{"event":"result"}"#)
        .unwrap_err()
        .to_string(),
      r#"result frame without id: {"event":"result"}"#
    );
    assert_eq!(
      parse_event(r#"{"event":"host_request","data":{}}"#)
        .unwrap_err()
        .to_string(),
      r#"host_request frame without id: {"event":"host_request","data":{}}"#
    );
    assert_eq!(
      parse_event(r#"{"event":"done","status":"ok"}"#)
        .unwrap_err()
        .to_string(),
      r#"done frame without id: {"event":"done","status":"ok"}"#
    );
  }

  #[test]
  fn id_requirements_match_the_ts_manager() {
    assert!(parse_event(r#"{"event":"done","status":"ok"}"#).is_err());
    assert!(parse_event(r#"{"event":"host_request","data":{}}"#).is_err());
    assert!(parse_event(r#"{"event":"host_request","id":null,"data":{}}"#).is_err());
    assert!(parse_event(r#"{"event":"display","id":null,"data":{}}"#).is_ok());
    assert!(parse_event(r#"{"event":"stdout","text":"x"}"#).is_ok());
    assert!(parse_event(r#"{"event":"error","evalue":"x"}"#).is_ok());
  }

  #[test]
  #[ignore = "timing fixture; run with --release --ignored --nocapture"]
  fn parse_event_data_frame_timing() {
    use std::hint::black_box;
    use std::time::Instant;

    fn display_frame(data_bytes: usize) -> String {
      json!({
          "event": "display",
          "id": "cell-1",
          "data": {
              crate::kernel::shared::ATTACHMENT_DISPLAY_MIME: {
                  "name": "bench.png",
                  "data": "A".repeat(data_bytes),
              }
          }
      })
      .to_string()
    }

    fn host_request_frame(entries: usize) -> String {
      json!({
          "event": "host_request",
          "id": "hr-1",
          "data": {
              "reason": "bench",
              "items": (0..entries)
                  .map(|i| json!({ "name": format!("entry-{i}"), "text": "x".repeat(48), "n": i }))
                  .collect::<Vec<_>>(),
          }
      })
      .to_string()
    }

    for (target, label, iters) in [
      (1024_usize, "1 KiB", 200_000_u32),
      (1024 * 1024, "1 MiB", 2_000),
      (10 * 1024 * 1024, "10 MiB", 200),
    ] {
      let display = display_frame(target.saturating_sub(120));
      let host = host_request_frame(((target - 60) / 85).max(1));
      for (kind, frame) in [
        ("display", display.as_str()),
        ("host_request", host.as_str()),
      ] {
        assert_eq!(
          parse_event(frame).expect("valid fixture frame").kind(),
          kind
        );
        for _ in 0..(iters / 20).max(1) {
          let _ = black_box(parse_event(black_box(frame)));
        }
        let start = Instant::now();
        for _ in 0..iters {
          let _ = black_box(parse_event(black_box(frame)));
        }
        let elapsed = start.elapsed();
        let per_frame = elapsed / iters;
        let throughput =
          frame.len() as f64 * f64::from(iters) / elapsed.as_secs_f64() / (1024.0 * 1024.0);
        println!(
                    "{label} {kind:>12} frame={frame_len:>9} bytes iters={iters:>6} per-frame={per_frame_us:>12.1} us throughput={throughput:8.1} MiB/s",
                    frame_len = frame.len(),
                    per_frame_us = per_frame.as_secs_f64() * 1e6,
                );
      }
    }
  }
}
