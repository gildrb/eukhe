use eukhe_bend::rules::model_roles::role_sources;
use eukhe_bend::{expect_core, Entry};
use eukhe_types::model_roles::ModelRole;

use crate::providers::tiny::Role;
use crate::resources::settings::cvar::{table, Cvars, Decl};

pub use eukhe_bend::rules::model_roles::RoleSource;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleModel {
  pub role: ModelRole,
  pub source: RoleSource,
  pub selector: Option<String>,
}

impl RoleModel {
  #[must_use]
  pub fn provider_model(&self) -> Option<(&str, &str)> {
    self.selector.as_deref().map(|selector| {
      let (provider, id) = selector.split_once('/').unwrap_or(("", selector));
      (
        provider,
        super::resolver::model_id_alias(provider, id).unwrap_or(id),
      )
    })
  }
}

/// Where a model role lives in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleTarget {
  Chat,
  Remote(&'static Decl),
  Local(Role, &'static Decl),
}

const ROLE_TARGETS: [(ModelRole, RoleTarget); 13] = [
  (ModelRole::Chat, RoleTarget::Chat),
  (ModelRole::Memory, RoleTarget::Remote(&table::MEMORY_MODEL)),
  (
    ModelRole::Auxiliary,
    RoleTarget::Remote(&table::AUXILIARY_MODEL),
  ),
  (ModelRole::Image, RoleTarget::Remote(&table::IMAGE_MODEL)),
  (
    ModelRole::Subagent,
    RoleTarget::Remote(&table::SUBAGENT_DEFAULT_MODEL),
  ),
  (ModelRole::Worker, RoleTarget::Remote(&table::WORKER_MODEL)),
  (
    ModelRole::Gateway,
    RoleTarget::Remote(&table::GATEWAY_SIGNAL_MODEL),
  ),
  (
    ModelRole::Query,
    RoleTarget::Remote(&table::RLM_QUERY_MODEL),
  ),
  (
    ModelRole::Titles,
    RoleTarget::Local(Role::Tiny, &table::MODEL_ROLE_TINY),
  ),
  (
    ModelRole::Judge,
    RoleTarget::Local(Role::Judge, &table::MODEL_ROLE_JUDGE),
  ),
  (
    ModelRole::Translate,
    RoleTarget::Local(Role::Translate, &table::MODEL_ROLE_TRANSLATE),
  ),
  (
    ModelRole::Speech,
    RoleTarget::Local(Role::Speech, &table::MODEL_ROLE_SPEECH),
  ),
  (
    ModelRole::Dictation,
    RoleTarget::Local(Role::Dictation, &table::MODEL_ROLE_DICTATION),
  ),
];

/// The setting of `role` (the `/model` hub).
///
/// # Panics
///
/// Panics when the compiled role-target table lacks an entry for `role`.
#[must_use]
pub fn role_target(role: ModelRole) -> RoleTarget {
  ROLE_TARGETS
    .iter()
    .find_map(|(candidate, target)| (*candidate == role).then_some(*target))
    .expect("every model role has a settings target")
}

#[must_use]
pub fn own_decl(role: ModelRole) -> Option<&'static Decl> {
  match role_target(role) {
    RoleTarget::Chat => None,
    RoleTarget::Remote(decl) | RoleTarget::Local(_, decl) => Some(decl),
  }
}

fn own_selector(cvars: &Cvars, role: ModelRole) -> Option<String> {
  if let Some(decl) = own_decl(role) {
    return cvars.optional_text(decl);
  }
  let provider = cvars.optional_text(&table::DEFAULT_PROVIDER)?;
  let model = cvars.optional_text(&table::DEFAULT_MODEL)?;
  Some(format!("{provider}/{model}"))
}

#[must_use]
pub fn all_roles_reach() -> Vec<ModelRole> {
  expect_core(Entry::ModelRoles, role_sources(|_| false, true))
    .into_iter()
    .filter_map(|(role, source)| match source {
      RoleSource::All => Some(role),
      RoleSource::Own | RoleSource::Default => None,
    })
    .collect()
}

#[must_use]
pub fn role_table(cvars: &Cvars) -> Vec<RoleModel> {
  let owns = ModelRole::ALL.map(|role| (role, own_selector(cvars, role)));
  let all = cvars.optional_text(&table::MODEL_ROLE_ALL);
  let sources = expect_core(
    Entry::ModelRoles,
    role_sources(
      |role| {
        owns
          .iter()
          .any(|(owner, own)| *owner == role && own.is_some())
      },
      all.is_some(),
    ),
  );
  owns
    .into_iter()
    .zip(sources)
    .map(|((role, own), (_, source))| RoleModel {
      role,
      source,
      selector: match source {
        RoleSource::Own => own,
        RoleSource::All => all.clone(),
        RoleSource::Default => None,
      },
    })
    .collect()
}

/// # Panics
#[must_use]
pub fn role_model(cvars: &Cvars, role: ModelRole) -> RoleModel {
  role_table(cvars)
    .into_iter()
    .find(|row| row.role == role)
    .expect("the role table holds every role")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllRolesOverride {
  pub role: ModelRole,
  pub selector: String,
  pub setting: &'static str,
  pub file: String,
}

#[must_use]
pub fn all_roles_overrides(
  settings: &crate::resources::settings::SettingsManager,
  selector: &str,
) -> Vec<AllRolesOverride> {
  let reach = all_roles_reach();
  role_table(settings.cvars())
    .into_iter()
    .filter(|row| reach.contains(&row.role))
    .filter_map(|row| {
      let runs = row.selector.filter(|runs| runs != selector)?;
      let decl = match row.source {
        RoleSource::Own => own_decl(row.role).unwrap_or(&table::DEFAULT_MODEL),
        RoleSource::All => &table::MODEL_ROLE_ALL,
        RoleSource::Default => return None,
      };
      Some(AllRolesOverride {
        role: row.role,
        selector: runs,
        setting: decl.id,
        file: settings.config_file(decl)?,
      })
    })
    .collect()
}
