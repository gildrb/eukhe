use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_bend::{decide, Entry};
use eukhe_chord::context::Context;

use super::decide::Stuck;
use super::entry::{mismatch, saturated};
use super::Runtime;
use crate::harness::types::GenerationHooks;
use crate::session::SessionResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
  pub(crate) cut: Option<Cut>,
  pub(crate) text: bool,
  pub(crate) broken: bool,
  pub(crate) pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
  pub(crate) window: u64,
  pub(crate) catalog: u64,
  pub(crate) prompt: u64,
  pub(crate) output: u64,
  pub(crate) cuttable: bool,
  pub(crate) lower: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
  Stands,
  Drops,
  Goes(Stuck),
}

pub(super) async fn pending(runtime: &Runtime, cx: &Context) -> SessionResult<bool> {
  let pending = Arc::new(AtomicBool::new(false));
  let api = runtime.hook_api();
  runtime
    .hooks()
    .each_required(
      |hooks: &GenerationHooks| hooks.pending_work.clone(),
      |hook| {
        let asked = hook(&api, cx);
        let pending = Arc::clone(&pending);
        async move {
          if asked.await? {
            pending.store(true, Ordering::Relaxed);
          }
          Ok(())
        }
      },
    )
    .await?;
  Ok(pending.load(Ordering::Relaxed))
}

pub(crate) fn walk(facts: Facts) -> Pick {
  let window = facts.cut.unwrap_or(Cut {
    window: 0,
    catalog: 0,
    prompt: 0,
    output: 0,
    cuttable: false,
    lower: false,
  });
  decide(
    Entry::Stop,
    |w| {
      w.tag(0)
        .bool(facts.cut.is_some())
        .bool(facts.text)
        .bool(facts.broken)
        .bool(facts.pending)
        .nat(saturated(window.window))
        .nat(saturated(window.catalog))
        .nat(saturated(window.prompt))
        .nat(saturated(window.output))
        .bool(window.cuttable);
    },
    |r| match r.tag_of(6, "a stop pick")? {
      0 => Ok(Pick::Stands),
      1 => facts
        .cut
        .map(|cut| {
          Pick::Goes(Stuck::Thought {
            window: cut.window,
            catalog: cut.catalog,
            prompt: cut.prompt,
            output: cut.output,
            cuttable: cut.cuttable,
            lower: cut.lower,
          })
        })
        .ok_or_else(|| mismatch("no LengthStop at a reply that was not cut")),
      2 => Ok(Pick::Goes(Stuck::Empty)),
      3 => Ok(Pick::Goes(Stuck::Leak)),
      4 => Err(mismatch("a Director that continues")),
      5 => Ok(Pick::Drops),
      6..=u32::MAX => Err(mismatch("a stop pick")),
    },
  )
}

pub(crate) fn rounds_note(max: u32, done: u32) -> Option<String> {
  decide(
    Entry::Stop,
    |w| {
      w.tag(1).nat(u64::from(max)).nat(u64::from(done));
    },
    |r| r.optional(|r| Ok(r.str()?.to_owned())),
  )
}
