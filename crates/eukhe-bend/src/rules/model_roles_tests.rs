use super::*;

/// The table pairs every role, in order, with `source(role)`.
fn table(source: impl Fn(ModelRole) -> RoleSource) -> Vec<(ModelRole, RoleSource)> {
  ModelRole::ALL
    .into_iter()
    .map(|role| (role, source(role)))
    .collect()
}

/// The sources come from the compiled core: nothing set is every
/// default; the all-roles setting alone reaches every role but speech
/// and dictation; every own setting wins over it; a chat own setting
/// beside the all-roles setting keeps the chat on its own model.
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
