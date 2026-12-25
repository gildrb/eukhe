use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{call, expect_core, Entry};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LayerKind {
  Autonomous,
  Reminder {
    text: String,
  },
  #[serde(rename_all = "camelCase")]
  ForceTool {
    tool: String,
    tries: u32,
    #[serde(default)]
    called: bool,
    #[serde(default)]
    missed: u32,
  },
}

impl LayerKind {
  #[must_use]
  pub fn code(&self) -> u64 {
    match self {
      Self::Autonomous => 1,
      Self::Reminder { .. } => 2,
      Self::ForceTool { .. } => 3,
    }
  }

  #[must_use]
  pub fn is_pushed(&self) -> bool {
    match self {
      Self::Reminder { .. } | Self::ForceTool { .. } => true,
      Self::Autonomous => false,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
  pub kind: LayerKind,
  pub budget: u64,
}

impl Layer {
  #[must_use]
  pub fn reminder(text: String) -> Self {
    Self {
      kind: LayerKind::Reminder { text },
      budget: 0,
    }
  }

  #[must_use]
  pub fn force_tool(tool: String, tries: u32) -> Self {
    Self {
      kind: LayerKind::ForceTool {
        tool,
        tries,
        called: false,
        missed: 0,
      },
      budget: 1,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
  Defer,
  Again,
  Yield,
  Stack(Layer),
  Leave,
  Abort,
  Lead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum End {
  Hand,
  Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loop {
  pub left: u64,
  pub stack: Vec<Layer>,
  pub end: Option<End>,
}

impl Loop {
  #[must_use]
  pub fn tick(self, verdicts: &[Verdict], cap: usize) -> Self {
    let count = |n: u64| n.min(NAT_MAX);
    let mut kinds: Vec<&LayerKind> = self.stack.iter().map(|layer| &layer.kind).collect();
    let mut w = Writer::new();
    w.nat(u64::try_from(cap).map_or(NAT_MAX, count));
    w.nat(count(self.left)).count(self.stack.len());
    for (at, layer) in self.stack.iter().enumerate().rev() {
      w.count(at).nat(count(layer.budget));
    }
    match self.end {
      None => w.none(),
      Some(End::Hand) => w.some().tag(1),
      Some(End::Failed) => w.some().tag(2),
    };
    w.count(verdicts.len());
    for verdict in verdicts {
      match verdict {
        Verdict::Defer => w.tag(0),
        Verdict::Again => w.tag(1),
        Verdict::Yield => w.tag(2),
        Verdict::Stack(pushed) => {
          let at = kinds.len();
          kinds.push(&pushed.kind);
          w.tag(3).count(at).nat(count(pushed.budget))
        }
        Verdict::Leave => w.tag(4),
        Verdict::Abort => w.tag(5),
        Verdict::Lead => w.tag(6),
      };
    }
    let request = expect_core(Entry::Director, w.finish());
    let reply = expect_core(Entry::Director, call(Entry::Director, &request));
    expect_core(Entry::Director, read_loop(&reply, &kinds))
  }
}

fn read_loop(reply: &str, kinds: &[&LayerKind]) -> Result<Loop, WireError> {
  let mut r = Reader::reply(reply)?;
  let left = r.nat()?;
  let layers = r.count()?;
  let mut stack = Vec::with_capacity(layers);
  for _ in 0..layers {
    let kind = r.count()?;
    let budget = r.nat()?;
    let Some(kind) = kinds.get(kind) else {
      return Err(::core::convert::Into::into(WireError::Malformed {
        at: 0,
        expected: "the number of a layer's kind",
      }));
    };
    stack.push(Layer {
      kind: (*kind).clone(),
      budget,
    });
  }
  stack.reverse();
  let end = if r.maybe()? {
    let at = reply.len();
    match r.tag_of(3, "an outcome")? {
      1 => Some(End::Hand),
      2 => Some(End::Failed),
      _ => {
        return Err(WireError::Malformed {
          at,
          expected: "the end of a loop (a hand back or a failure)",
        })
      }
    }
  } else {
    None
  };
  r.end()?;
  Ok(Loop { left, stack, end })
}
