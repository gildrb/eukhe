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
mod tests {
  use super::*;

  fn table(source: impl Fn(ModelRole) -> RoleSource) -> Vec<(ModelRole, RoleSource)> {
    ModelRole::ALL
      .into_iter()
      .map(|role| (role, source(role)))
      .collect()
  }

  #[test]
  fn the_core_decides_every_role_source() {
    let local = |role: ModelRole| matches!(role, ModelRole::Speech | ModelRole::Dictation);
    assert_eq!(
      [
        role_sources(|_| false, /*all*/ false).unwrap(),
        role_sources(|_| false, /*all*/ true).unwrap(),
        role_sources(|_| true, /*all*/ true).unwrap(),
        role_sources(|role| role == ModelRole::Chat, /*all*/ true).unwrap(),
      ],
      [
        table(|_| RoleSource::Default),
        table(|role| if local(role) {
          RoleSource::Default
        } else {
          RoleSource::All
        }),
        table(|_| RoleSource::Own),
        table(|role| match role {
          ModelRole::Chat => RoleSource::Own,
          ModelRole::Speech | ModelRole::Dictation => RoleSource::Default,
          ModelRole::Memory
          | ModelRole::Auxiliary
          | ModelRole::Image
          | ModelRole::Subagent
          | ModelRole::Worker
          | ModelRole::Gateway
          | ModelRole::Query
          | ModelRole::Titles
          | ModelRole::Judge
          | ModelRole::Translate => RoleSource::All,
        }),
      ]
    );
  }
}
