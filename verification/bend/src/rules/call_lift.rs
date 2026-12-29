use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCall<'a> {
  pub family: &'a str,
  pub rev: &'a str,
  pub keys: Vec<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lift {
  Unknown,
  Current,
  Stranded,
  Lifted {
    rev: String,
    args: Vec<Arg>,
    receipts: Vec<Receipt>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
  Kept { index: usize, key: String },
  Added { key: String, json: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
  Renamed { from: String, to: String },
  Clashed { from: String, to: String },
  Filled { key: String },
}

#[must_use]
pub fn lift(calls: &[StoredCall<'_>]) -> Vec<Lift> {
  let mut request = Writer::new();
  request.list(calls, |w, stored| {
    w.str(stored.family)
      .str(stored.rev)
      .list(&stored.keys, |w, key| {
        w.str(key);
      });
  });
  Entry::CallLift.evaluate(&mut request, |reply| {
    reply.one_per(calls.len(), "one lift per call", get_lift)
  })
}

fn get_lift(reply: &mut Reader<'_>) -> Result<Lift, WireError> {
  Ok(match reply.tag_of(4, "a lift")? {
    0 => Lift::Unknown,
    1 => Lift::Current,
    2 => Lift::Stranded,
    _ => {
      let rev = reply.str()?.to_string();
      let args = reply.list(|reply| {
        Ok(if let 0 = reply.tag_of(2, "an argument")? {
          Arg::Kept {
            index: usize::try_from(reply.nat()?)
              .map_err(|_| WireError::malformed("an argument index"))?,
            key: reply.str()?.to_string(),
          }
        } else {
          Arg::Added {
            key: reply.str()?.to_string(),
            json: reply.str()?.to_string(),
          }
        })
      })?;
      let receipts = reply.list(|reply| {
        Ok(match reply.tag_of(3, "a receipt")? {
          0 => Receipt::Renamed {
            from: reply.str()?.to_string(),
            to: reply.str()?.to_string(),
          },
          1 => Receipt::Clashed {
            from: reply.str()?.to_string(),
            to: reply.str()?.to_string(),
          },
          _ => Receipt::Filled {
            key: reply.str()?.to_string(),
          },
        })
      })?;
      Lift::Lifted {
        rev,
        args,
        receipts,
      }
    }
  })
}

#[cfg(test)]
#[path = "call_lift_tests.rs"]
mod tests;
