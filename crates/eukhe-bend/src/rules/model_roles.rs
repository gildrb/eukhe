use eukhe_types::model_roles::ModelRole;

use crate::wire::{WireError, Writer};
use crate::{Entry, Error};

const ALL_SELECTOR: u64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleSource {
  Own,
  All,
  Default,
}

/// # Errors
pub fn role_sources(
  own: impl Fn(ModelRole) -> bool,
  all: bool,
) -> Result<Vec<(ModelRole, RoleSource)>, Error> {
  let mut request = Writer::new();
  for (id, role) in (1u64..).zip(ModelRole::ALL) {
    request.optional(own(role).then_some(id), Writer::nat);
  }
  request.optional(all.then_some(ALL_SELECTOR), Writer::nat);
  Entry::ModelRoles.query(&mut request, |reader| {
    reader.exact_count(ModelRole::ALL.len(), "one row per model role")?;
    let mut rows = Vec::with_capacity(ModelRole::ALL.len());
    for (tag, role) in (0u32..).zip(ModelRole::ALL) {
      if reader.tag()? != tag {
        return Err(WireError::malformed(
          "the model roles in ModelRole::ALL order",
        ));
      }
      let source = match reader.tag_of(3, "a model role source")? {
        0 => {
          if reader.nat()? != u64::from(tag) + 1 {
            return Err(WireError::malformed("the role's own selector"));
          }
          RoleSource::Own
        }
        1 => {
          if reader.nat()? != ALL_SELECTOR {
            return Err(WireError::malformed("the all-roles selector"));
          }
          RoleSource::All
        }
        _ => RoleSource::Default,
      };
      rows.push((role, source));
    }
    Ok(rows)
  })
}

#[cfg(test)]
#[path = "model_roles_tests.rs"]
mod tests;
