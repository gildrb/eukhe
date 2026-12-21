//! Run concurrency: the size preset, capped by explicit user concurrency.

use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;
use eukhe_types::workflow::{WorkflowLimits, WorkflowSize};

/// The limits of a run of `size` in a session whose
/// `subagentMaxConcurrency` is `subagent_max_concurrency` (`0`:
/// unlimited): the size's concurrency, at most the cap.
#[must_use]
pub fn effective_limits(size: WorkflowSize, subagent_max_concurrency: u32) -> WorkflowLimits {
  let limits = size.limits();
  let mut request = Writer::new();
  request
    .tag(1)
    .u32(limits.concurrency)
    .u32(subagent_max_concurrency);
  Entry::WorkflowAdmission.evaluate(&mut request, |reader| {
    Ok(WorkflowLimits {
      concurrency: reader.u32()?,
    })
  })
}
