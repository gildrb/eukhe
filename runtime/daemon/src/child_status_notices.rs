use serde_json::Value;

pub(crate) const RESERVED_CUSTOM_KINDS: [&str; 2] = [
  eukhe_core::orchestration::children::parent_notice::RLM_CHILD_TERMINAL_NOTICE_CUSTOM_TYPE,
  eukhe_core::orchestration::children::parent_notice::RLM_CHILD_FAILURE_CUSTOM_TYPE,
];

pub(crate) fn is_reserved_child_status_custom_type(custom_message: &Value) -> bool {
  matches!(
    custom_message.get("customType").and_then(Value::as_str),
    Some(
      eukhe_core::orchestration::children::parent_notice::RLM_CHILD_TERMINAL_NOTICE_CUSTOM_TYPE
        | eukhe_core::orchestration::children::parent_notice::RLM_CHILD_FAILURE_CUSTOM_TYPE
    )
  )
}

pub(crate) fn reserved_intake_error() -> String {
  format!(
        "Invalid customMessage: the {} custom types are reserved for daemon-injected RLM child status notices",
        RESERVED_CUSTOM_KINDS.join("/")
    )
}

#[cfg(test)]
#[path = "child_status_notices_tests.rs"]
mod tests;
