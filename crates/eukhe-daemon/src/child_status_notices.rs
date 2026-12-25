use serde_json::Value;

/// The custom kinds ONLY the daemon's notice producer creates (eukhe-core
/// `rlm_notices`): the terminal-notice and failure rows.
pub(crate) const RESERVED_CUSTOM_KINDS: [&str; 2] = [
  eukhe_core::durable::children::parent_notice::RLM_CHILD_TERMINAL_NOTICE_CUSTOM_TYPE,
  eukhe_core::durable::children::parent_notice::RLM_CHILD_FAILURE_CUSTOM_TYPE,
];

/// Whether one custom row claims a reserved child-status kind (exact
/// match, case sensitive — never a prefix family).
pub(crate) fn is_reserved_child_status_custom_type(custom_message: &Value) -> bool {
  matches!(
    custom_message.get("customType").and_then(Value::as_str),
    Some(
      eukhe_core::durable::children::parent_notice::RLM_CHILD_TERMINAL_NOTICE_CUSTOM_TYPE
        | eukhe_core::durable::children::parent_notice::RLM_CHILD_FAILURE_CUSTOM_TYPE
    )
  )
}

/// The loud intake rejection for a caller-supplied row claiming a
/// reserved kind (one string on every client surface, so the rule reads
/// as one rule).
pub(crate) fn reserved_intake_error() -> String {
  format!(
        "Invalid customMessage: the {} custom types are reserved for daemon-injected RLM child status notices",
        RESERVED_CUSTOM_KINDS.join("/")
    )
}

#[cfg(test)]
#[path = "child_status_notices_tests.rs"]
mod tests;
