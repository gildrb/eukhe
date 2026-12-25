use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;
use eukhe_types::workflow::{WorkflowLimits, WorkflowSize};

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
