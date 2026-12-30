use std::collections::{HashSet, VecDeque};
use std::ops::ControlFlow;
use std::sync::Arc;

use eukhe_bend::rules::frames::{self, Id, Length, Typed, Verdict};
use serde_json::Value;

use crate::execution::kernel::protocol::{parse_event, Event, ProtocolLineError};
use crate::execution::kernel::shared::host_request_type;

pub(crate) const MAX_PROTOCOL_LINE_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const FRAME_HEAD_BYTES: usize = 4096;
pub(crate) const MAX_HANDLED_HOST_REQUEST_IDS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawFrame<'a> {
  Line(&'a [u8]),
  Oversize(&'a [u8]),
}

pub(crate) struct FrameSplitter {
  max: usize,
  tail: Vec<u8>,
  skipping: bool,
}

impl FrameSplitter {
  pub(crate) fn new(max: usize) -> Self {
    Self {
      max,
      tail: Vec::new(),
      skipping: false,
    }
  }

  pub(crate) fn feed(
    &mut self,
    mut bytes: &[u8],
    on_frame: &mut impl FnMut(RawFrame<'_>) -> ControlFlow<()>,
  ) -> ControlFlow<()> {
    while !bytes.is_empty() {
      let newline = bytes.iter().position(|&b| b == b'\n');
      if self.skipping {
        let Some(at) = newline else {
          return ControlFlow::Continue(());
        };
        self.skipping = false;
        bytes = &bytes[at + 1..];
        continue;
      }
      let Some(at) = newline else {
        if self.tail.len() + bytes.len() > self.max {
          let head = self.take_head(bytes);
          self.skipping = true;
          return on_frame(RawFrame::Oversize(&head));
        }
        self.tail.extend_from_slice(bytes);
        return ControlFlow::Continue(());
      };
      let (line, rest) = (&bytes[..at], &bytes[at + 1..]);
      bytes = rest;
      let flow = if self.tail.len() + line.len() > self.max {
        let head = self.take_head(line);
        on_frame(RawFrame::Oversize(&head))
      } else if self.tail.is_empty() {
        if blank(line) {
          ControlFlow::Continue(())
        } else {
          on_frame(RawFrame::Line(line))
        }
      } else {
        self.tail.extend_from_slice(line);
        let flow = if blank(&self.tail) {
          ControlFlow::Continue(())
        } else {
          on_frame(RawFrame::Line(&self.tail))
        };
        self.tail.clear();
        flow
      };
      flow?;
    }
    ControlFlow::Continue(())
  }

  fn take_head(&mut self, more: &[u8]) -> Vec<u8> {
    let mut head = std::mem::take(&mut self.tail);
    head.truncate(FRAME_HEAD_BYTES);
    let room = FRAME_HEAD_BYTES - head.len();
    head.extend_from_slice(&more[..room.min(more.len())]);
    head
  }
}

fn blank(line: &[u8]) -> bool {
  line.iter().all(u8::is_ascii_whitespace)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refusal {
  #[error("host request frame exceeds the {max}-byte protocol line limit")]
  Oversize { max: usize },
  #[error("host request type \"{kind}\" is not available in this session")]
  KindNotServed { kind: String },
  #[error("host request payload must be an object with a string type")]
  NoKind,
  #[error("host request id \"{id}\" was already used")]
  DuplicateId { id: String },
}

impl Refusal {
  pub(crate) fn reply(&self) -> Value {
    let status = matches!(self, Self::DuplicateId { .. })
      .then_some("duplicate")
      .unwrap_or("error");
    serde_json::json!({ "status": status, "error": self.to_string() })
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ProtocolFault {
  #[error("oversized protocol line: exceeds {max} bytes ({kind} frame)")]
  Oversize { kind: String, max: usize },
  #[error("protocol line is not UTF-8")]
  NotUtf8,
  #[error(transparent)]
  Malformed(#[from] ProtocolLineError),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Admission {
  Serve(Event),
  Refuse { id: String, refusal: Refusal },
  Drop(ProtocolFault),
  Fail(ProtocolFault),
}

pub(crate) struct Gate {
  max: usize,
  seen: HashSet<Arc<str>>,
  order: VecDeque<Arc<str>>,
}

impl Gate {
  pub(crate) fn new(max: usize) -> Self {
    Self {
      max,
      seen: HashSet::new(),
      order: VecDeque::new(),
    }
  }

  fn fresh(&mut self, id: &str) -> Id {
    if self.seen.contains(id) {
      return Id::Seen;
    }
    let id = Arc::<str>::from(id);
    self.seen.insert(Arc::clone(&id));
    self.order.push_back(id);
    if self.order.len() > MAX_HANDLED_HOST_REQUEST_IDS {
      if let Some(oldest) = self.order.pop_front() {
        self.seen.remove(&oldest);
      }
    }
    Id::Fresh
  }

  pub(crate) fn admit(&mut self, frame: RawFrame<'_>, serves: &impl Fn(&str) -> bool) -> Admission {
    match frame {
      RawFrame::Line(bytes) => {
        let Ok(line) = std::str::from_utf8(bytes) else {
          return Admission::Fail(ProtocolFault::NotUtf8);
        };
        match parse_event(line) {
          Ok(Event::HostRequest { id, data, origin }) => {
            let fresh = self.fresh(&id);
            let kind = data.as_object().and_then(host_request_type);
            let typed = kind.map_or(Typed::Unnamed, |kind| {
              if serves(kind) {
                Typed::Served
              } else {
                Typed::NotServed
              }
            });
            let verdict = frames::admit(self.max, fresh, Length::Bytes(bytes.len()), typed);
            if verdict == Verdict::Serve {
              Admission::Serve(Event::HostRequest { id, data, origin })
            } else {
              self.refuse(verdict, id, kind)
            }
          }
          Ok(event) => Admission::Serve(event),
          Err(reason) => Admission::Fail(ProtocolFault::Malformed(reason)),
        }
      }
      RawFrame::Oversize(head) => {
        let (kind, id) = frame_header(head);
        match (kind, id) {
          (Some("host_request"), Some(id)) => {
            let fresh = self.fresh(id);
            // The type of an oversized frame is not read.
            let verdict = frames::admit(self.max, fresh, Length::PastLimit, Typed::Unnamed);
            if verdict == Verdict::Serve {
              unreachable!("the compiled core never serves a frame past the limit")
            }
            self.refuse(verdict, id.to_string(), None)
          }
          (Some(kind @ ("stdout" | "stderr" | "display")), _) => {
            Admission::Drop(ProtocolFault::Oversize {
              kind: kind.to_string(),
              max: self.max,
            })
          }
          (kind, _) => Admission::Fail(ProtocolFault::Oversize {
            kind: kind.unwrap_or("unknown").to_string(),
            max: self.max,
          }),
        }
      }
    }
  }

  fn refuse(&self, verdict: Verdict, id: String, kind: Option<&str>) -> Admission {
    let refusal = match (verdict, kind) {
      (Verdict::Duplicate, _) => Refusal::DuplicateId { id: id.clone() },
      (Verdict::Oversize, _) => Refusal::Oversize { max: self.max },
      (Verdict::NotServed, Some(kind)) => Refusal::KindNotServed {
        kind: kind.to_owned(),
      },
      (Verdict::Serve | Verdict::Kindless | Verdict::NotServed, _) => Refusal::NoKind,
    };
    Admission::Refuse { id, refusal }
  }
}

fn frame_header(head: &[u8]) -> (Option<&str>, Option<&str>) {
  // A head cut inside a multi-byte character reads up to the cut.
  let text = std::str::from_utf8(head)
    .unwrap_or_else(|error| std::str::from_utf8(&head[..error.valid_up_to()]).unwrap_or_default());
  let Some(rest) = text.strip_prefix(r#"{"event":""#) else {
    return (None, None);
  };
  let Some((kind, rest)) = rest.split_once('"') else {
    return (None, None);
  };
  let id = rest
    .strip_prefix(r#","id":""#)
    .and_then(|rest| rest.split_once('"'))
    .map(|(id, _)| id)
    .filter(|id| !id.is_empty() && !id.contains('\\'));
  (Some(kind), id)
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
