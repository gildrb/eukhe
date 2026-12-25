use eukhe_types::session::CustomMessage;

use crate::kernel::bootstrap::UnavailablePythonSkills;

/// The notice's `customType` (TS `PYTHON_SKILLS_UNAVAILABLE_CUSTOM_TYPE`).
pub const PYTHON_SKILLS_UNAVAILABLE_CUSTOM_TYPE: &str = "python_skills_unavailable";

/// The notice text (TS `_onPythonSkillsUnavailable`'s builder): the
/// `[python-skills-unavailable]` header, the per-skill import errors, and
/// the fix hint.
#[must_use]
pub fn notice_content(errors: &UnavailablePythonSkills) -> String {
  let mut lines = vec!["[python-skills-unavailable]".to_string(), String::new()];
  lines.push(
        "These installed Python skill modules failed to import into the Python kernel, so calling them raises an error:".to_string(),
    );
  for (name, error) in errors {
    lines.push(format!("- {name}: {error}"));
  }
  lines.push(String::new());
  lines.push(
        "Their shell command forms fail the same way. Fix the import error first (a missing package of no lock: add it to the project's with `eukhe kernel lock <pkg>`), or use another approach.".to_string(),
    );
  lines.join("\n")
}

/// The `python_skills_unavailable` row for a boot whose skill imports failed.
pub(super) fn notice(errors: &UnavailablePythonSkills) -> super::CustomNotice {
  super::CustomNotice::new(
    PYTHON_SKILLS_UNAVAILABLE_CUSTOM_TYPE,
    notice_content(errors),
    true,
    Some(serde_json::json!({
        "skills": errors.iter().map(|(name, _)| name).collect::<Vec<_>>(),
    })),
  )
}

/// The next-turn notice row: display true, `details.skills` naming the
/// failed import names (TS `sendCustomMessage` with `deliverAs:
/// "nextTurn"` — the row rides the next admitted turn ahead of its
/// prompt).
#[must_use]
pub fn notice_message(errors: &UnavailablePythonSkills) -> CustomMessage {
  let notice = notice(errors);
  CustomMessage {
    custom_type: notice.custom_type,
    content: eukhe_types::ai::UserContent::Text(notice.text),
    display: notice.display,
    details: notice.details,
    timestamp: notice.timestamp,
    rest: serde_json::Map::default(),
  }
}

#[cfg(test)]
#[path = "skills_unavailable_notice_tests.rs"]
mod tests;
