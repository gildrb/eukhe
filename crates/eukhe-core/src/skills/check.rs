use eukhe_bend::wire::Writer;
use eukhe_bend::{Entry, Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SkillCheck {
  pub(super) loaded: bool,
  pub(super) name: String,
  pub(super) messages: Vec<String>,
}

/// # Errors
pub(super) fn check_skill(
  name: Option<&str>,
  parent: &str,
  description: Option<&str>,
) -> Result<SkillCheck, Error> {
  let mut request = Writer::new();
  request.tag(0);
  request.optional(name, Writer::str);
  request.str(parent);
  request.optional(description, Writer::str);
  Entry::SkillLoad.query(&mut request, |reader| {
    let loaded = reader.bool()?;
    let name = reader.str()?.to_string();
    let count = reader.count()?;
    let mut messages = Vec::with_capacity(count.min(8));
    for _ in 0..count {
      messages.push(reader.str()?.to_string());
    }
    Ok(SkillCheck {
      loaded,
      name,
      messages,
    })
  })
}

/// # Errors
pub(super) fn template_description(description: Option<&str>, body: &str) -> Result<String, Error> {
  let mut request = Writer::new();
  request.tag(1);
  request.optional(description, Writer::str);
  request.str(body);
  Entry::SkillLoad.query(&mut request, |reader| Ok(reader.str()?.to_string()))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_skill_checks_come_from_the_compiled_core() {
    let long = format!("{}-", "é".repeat(32));
    assert_eq!(
      (
        check_skill(Some(&long), "dir", Some("d")).expect("a check"),
        template_description(None, "\n  hi  \nnext").expect("a description"),
      ),
      (
        SkillCheck {
          loaded: true,
          name: long.clone(),
          messages: vec![
            format!("name \"{long}\" does not match parent directory \"dir\""),
            "name exceeds 64 characters (65)".to_string(),
            "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)"
              .to_string(),
            "name must not start or end with a hyphen".to_string(),
          ],
        },
        "hi".to_string(),
      )
    );
  }
}
