use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// A stored call as the lift reads it: its stamp's family and rev, and
/// its argument names in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCall<'a> {
  pub family: &'a str,
  pub rev: &'a str,
  pub keys: Vec<&'a str>,
}

/// The lift of one stored call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lift {
  /// The table has no such family: the call is untouched.
  Unknown,
  /// The call is at its family's current rev: untouched.
  Current,
  /// No chain of steps lifts the call's rev to the current one: the call
  /// is kept as stored.
  Stranded,
  /// The call speaks the current rev `rev` with `args`, in order.
  Lifted {
    rev: String,
    args: Vec<Arg>,
    receipts: Vec<Receipt>,
  },
}

/// An argument of a lifted call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
  /// The stored argument at `index` (in the stored order), named `key`.
  Kept { index: usize, key: String },
  /// An argument a step added, with its JSON value.
  Added { key: String, json: String },
}

/// What a step did to the arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
  /// The argument `from` is now named `to`.
  Renamed { from: String, to: String },
  /// `from` was not renamed: `to` was taken; both are kept.
  Clashed { from: String, to: String },
  /// `key` was missing and added.
  Filled { key: String },
}

/// The lift of each call, in order: one entry call for a transcript's
/// calls. A call's names come from a stored model reply, far below the
/// wire's longest string, so the request always fits.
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
