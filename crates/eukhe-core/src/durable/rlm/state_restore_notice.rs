use crate::kernel::state_snapshot::RestoreResult;

/// The notice's `customType` (TS `IPYTHON_STATE_RESTORED_CUSTOM_TYPE`).
pub const IPYTHON_STATE_RESTORED_CUSTOM_TYPE: &str = "ipython_state_restored";

/// The notice text for `result`, or `None` when nothing was lost (every
/// snapshot name revived).
#[must_use]
pub fn notice_content(result: &RestoreResult) -> Option<String> {
  let lost = result
    .failed
    .iter()
    .map(|skip| skip.name.as_str())
    .collect::<Vec<_>>()
    .join(", ");
  match (result.restored.is_empty(), lost.is_empty()) {
        (false, true) => None,
        (true, true) => Some(
            "[python-state-restored] The Python kernel restarted without its earlier state; re-create the variables, imports, and data you need.".to_string(),
        ),
        (true, false) => Some(format!(
            "[python-state-restored] The Python kernel restarted without its earlier state; re-create what you need of: {lost}."
        )),
        (false, false) => Some(format!(
            "[python-state-restored] The Python kernel restarted; these names were lost, re-create them if needed: {lost}."
        )),
    }
}

#[cfg(test)]
#[path = "state_restore_notice_tests.rs"]
mod tests;
