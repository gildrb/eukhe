use eukhe_types::model_roles::ModelRole;

use crate::wire::{WireError, Writer};
use crate::{Entry, Error};

/// The selector id of the all-roles setting (a role's own id is its index
/// in `ModelRole::ALL` plus 1).
const ALL_SELECTOR: u64 = 0;

/// Where a role's model comes from (`bend/model_roles.bend` `Src`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleSource {
  /// The role's own setting.
  Own,
  /// The all-roles setting (`modelRoles.all`).
  All,
  /// The role's default (its chain, the session model, ...).
  Default,
}

/// The source of every role, in `ModelRole::ALL` order, from the compiled
/// core. `own(role)`: the role's own setting is set; `all`:
/// `modelRoles.all` is set.
///
/// # Errors
///
/// A core failure, or a reply out of shape ([`WireError::Malformed`]):
/// rows other than `ModelRole::ALL` in order, an own row naming another
/// role's setting, an all-roles row naming another selector than the
/// all-roles one.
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
        // `tag_of` answers a tag below 3: this is 2.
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
