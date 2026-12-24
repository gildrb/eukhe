use std::borrow::Borrow;
use std::hash::{DefaultHasher, Hash, Hasher};

use eukhe_bend::wire::{read_reply, WireError, Writer, NAT_MAX};
use eukhe_bend::{Entry, Stepper};
use eukhe_durable::types::{EntryId, EntryRecord};
use eukhe_types::pi_ai::{AssistantContentBlock, Message, UserContentBlock};

#[derive(Debug, Default)]
pub struct WorkLedger {
  core: Option<Stepper>,
  work: u64,
  read: usize,
  last: Option<EntryId>,
}

enum Answer {
  Read,
  Again,
}

impl WorkLedger {
  pub fn read_entries<E: Borrow<EntryRecord>>(&mut self, entries: &[E]) {
    let answer = match self.view(entries) {
      Ok(Answer::Again) => {
        self.read = 0;
        self.view(entries).and_then(|answer| match answer {
          Answer::Read => Ok(answer),
          Answer::Again => Err(
            WireError::Malformed {
              at: 0,
              expected: "a ledger that reads a view from its start",
            }
            .into(),
          ),
        })
      }
      answer => answer,
    };
    eukhe_bend::expect_core(Entry::Work, answer);
  }

  pub fn read_page(&mut self, entries: &[EntryRecord]) {
    let mut request = Writer::new();
    request.tag(1);
    put_entries(&mut request, entries);
    let answer = self.send(request);
    eukhe_bend::expect_core(Entry::Work, answer);
  }

  pub fn read_note(&mut self, text: &str) {
    let mut request = Writer::new();
    request.tag(2).nat(fingerprint(&("note", text)));
    let answer = self.send(request);
    eukhe_bend::expect_core(Entry::Work, answer);
  }

  #[must_use]
  pub fn last(&self) -> Option<EntryId> {
    self.last
  }

  #[must_use]
  pub fn count(&self) -> u64 {
    self.work
  }

  fn view<E: Borrow<EntryRecord>>(&mut self, entries: &[E]) -> Result<Answer, eukhe_bend::Error> {
    let at = self
      .read
      .checked_sub(1)
      .and_then(|place| entries.get(place));
    let mut request = Writer::new();
    request.tag(0);
    request.optional(
      at.map(|entry| entry.borrow().id.get().min(NAT_MAX)),
      Writer::nat,
    );
    put_entries(&mut request, entries.get(self.read..).unwrap_or_default());
    self.send(request)
  }

  fn send(&mut self, mut request: Writer) -> Result<Answer, eukhe_bend::Error> {
    let request = request.finish()?;
    let core = match &mut self.core {
      Some(core) => core,
      slot @ None => {
        let (core, ()) = Stepper::open_with(Entry::Work, |_| {}, |_| Ok(()))?;
        slot.insert(core)
      }
    };
    let reply = core.step(&request)?;
    let update = read_reply(&reply, |reader| {
      if reader.tag_of(2, "a ledger's answer")? == 1 {
        return Ok(None);
      }
      let work = reader.nat()?;
      let read = usize::try_from(reader.nat()?).unwrap_or(usize::MAX);
      let last = reader.optional(|r| Ok(EntryId::from_number(r.nat()?)))?;
      Ok(Some((work, read, last)))
    })?;
    let Some((work, read, last)) = update else {
      return Ok(Answer::Again);
    };
    self.work = work;
    self.read = read;
    self.last = last;
    Ok(Answer::Read)
  }
}

fn fingerprint(value: &impl Hash) -> u64 {
  let mut hasher = DefaultHasher::new();
  value.hash(&mut hasher);
  short(&hasher)
}

fn short(hasher: &DefaultHasher) -> u64 {
  hasher.finish() >> 18
}

fn put_entries<E: Borrow<EntryRecord>>(request: &mut Writer, entries: &[E]) {
  request.count(entries.len());
  for entry in entries {
    let entry = entry.borrow();
    request.nat(entry.id.get().min(NAT_MAX));
    let blocks = entry
      .model
      .iter()
      .flatten()
      .map(|message| match message {
        Message::Assistant(assistant) => assistant.content.len(),
        Message::ToolResult(_) | Message::System(_) | Message::User(_) => 1,
      })
      .sum();
    request.count(blocks);
    for message in entry.model.iter().flatten() {
      match message {
        Message::Assistant(assistant) => {
          for block in &assistant.content {
            match block {
              AssistantContentBlock::ToolCall(call) => {
                request.tag(0).nat(fingerprint(&call.id)).nat(fingerprint(&(
                  "call",
                  &call.name,
                  &call.arguments,
                )));
              }
              AssistantContentBlock::Text(_) => {
                request.tag(2);
              }
              AssistantContentBlock::Thinking(_) => {
                request.tag(3);
              }
            }
          }
        }
        Message::ToolResult(result) => {
          let mut hasher = DefaultHasher::new();
          "result".hash(&mut hasher);
          result.tool_name.hash(&mut hasher);
          for block in &result.content {
            match block {
              UserContentBlock::Text(text) => {
                "text".hash(&mut hasher);
                text.text.hash(&mut hasher);
              }
              UserContentBlock::Image(image) => {
                "image".hash(&mut hasher);
                image.mime_type.hash(&mut hasher);
                image.data.hash(&mut hasher);
              }
            }
          }
          result.is_error.hash(&mut hasher);
          request
            .tag(1)
            .nat(fingerprint(&result.tool_call_id))
            .nat(short(&hasher));
        }
        Message::User(_) => {
          request.tag(4);
        }
        Message::System(_) => {
          request.tag(5);
        }
      }
    }
  }
}
