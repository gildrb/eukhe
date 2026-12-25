use eukhe_bend::wire::Writer;
use eukhe_bend::{Entry, Error};

/// What the loader makes of a skill file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SkillCheck {
  /// It loads: its description is not blank.
  pub(super) loaded: bool,
  /// Its name: the frontmatter's unless missing or empty, else its dir's.
  pub(super) name: String,
  /// Every message, the description's first.
  pub(super) messages: Vec<String>,
}

/// The check of a skill file whose frontmatter has `name` and
/// `description` (each when it is a string), in a dir named `parent`.
///
/// # Errors
///
/// [`Error`] when a string does not fit the wire (more than
/// [`eukhe_bend::wire::STR_MAX`] chars), or from an inconsistent build.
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

/// The description of a template whose frontmatter has `description`
/// (when it is a string), with this `body`.
///
/// # Errors
///
/// As [`check_skill`].
pub(super) fn template_description(description: Option<&str>, body: &str) -> Result<String, Error> {
  let mut request = Writer::new();
  request.tag(1);
  request.optional(description, Writer::str);
  request.str(body);
  Entry::SkillLoad.query(&mut request, |reader| Ok(reader.str()?.to_string()))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
