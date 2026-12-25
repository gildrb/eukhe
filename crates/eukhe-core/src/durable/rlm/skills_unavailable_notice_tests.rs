use super::*;

fn errors() -> UnavailablePythonSkills {
  vec![
    ("lookup".to_string(), "No module named 'lookup'".to_string()),
    ("edit".to_string(), "boom".to_string()),
  ]
}

#[test]
fn notice_names_each_failed_skill_and_its_error() {
  let message = notice_message(&errors());
  assert_eq!(message.custom_type, "python_skills_unavailable");
  assert!(message.display);
  assert_eq!(
    message.details,
    Some(serde_json::json!({ "skills": ["lookup", "edit"] }))
  );
  let eukhe_types::ai::UserContent::Text(content) = &message.content else {
    panic!("text content");
  };
  assert_eq!(
            content,
            "[python-skills-unavailable]\n\nThese installed Python skill modules failed to import into the Python kernel, so calling them raises an error:\n- lookup: No module named 'lookup'\n- edit: boom\n\nTheir shell command forms fail the same way. Fix the import error first (a missing package of no lock: add it to the project's with `eukhe kernel lock <pkg>`), or use another approach."
        );
}
