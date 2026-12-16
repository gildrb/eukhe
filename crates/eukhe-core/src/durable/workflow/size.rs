//! The limits a run works under: the size's, with the concurrency capped
//! by `subagentMaxConcurrency`. The rule is the Bend model's `effective`
//! (`bend/workflow.bend`, law `wf_limits_effective`), run by the compiled
//! core.

use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;
use eukhe_types::workflow::{WorkflowLimits, WorkflowSize};

/// The limits of a run of `size` in a session whose
/// `subagentMaxConcurrency` is `subagent_max_concurrency` (`0`:
/// unlimited): the size's concurrency, at most the cap, and the size's
/// `max_agents`.
#[must_use]
pub fn effective_limits(size: WorkflowSize, subagent_max_concurrency: u32) -> WorkflowLimits {
    let limits = size.limits();
    let mut request = Writer::new();
    request
        .tag(1)
        .u32(limits.concurrency)
        .u32(limits.max_agents)
        .u32(subagent_max_concurrency);
    Entry::Workflow.evaluate(&mut request, |reader| {
        Ok(WorkflowLimits {
            concurrency: reader.u32()?,
            max_agents: reader.u32()?,
        })
    })
}
