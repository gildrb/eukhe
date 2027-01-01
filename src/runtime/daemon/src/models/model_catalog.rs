use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_types::ai::{AccountOffer, Model, ThinkingLevelMap};
use serde_json::{json, Value};

use crate::worker::{CommandResult, Worker};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
  dev: u64,
  ino: u64,
  len: u64,
  mtime_sec: i64,
  mtime_nsec: i64,
  ctime_sec: i64,
  ctime_nsec: i64,
}

type FileStamp = Option<FileIdentity>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CatalogFiles {
  models: FileStamp,
  refresh: FileStamp,
  auth: FileStamp,
}

struct CachedCatalog {
  files: CatalogFiles,
  snapshot: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TraitsKey {
  provider: String,
  id: Arc<str>,
  name: Arc<str>,
  api: String,
  base_url: String,
  reasoning: bool,
  thinking_level_map: Option<ThinkingLevelMap>,
}

impl TraitsKey {
  fn matches(&self, model: &Model) -> bool {
    self.provider == model.provider
      && self.id.as_ref() == model.id.as_ref()
      && self.name.as_ref() == model.name.as_ref()
      && self.api == model.api.as_str()
      && self.base_url == model.base_url
      && self.reasoning == model.reasoning
      && self.thinking_level_map == model.thinking_level_map
  }
}

#[derive(Clone)]
struct CatalogTraits {
  thinking_levels: Value,
  service_tiers: Value,
}

type TraitsCache = HashMap<u64, Vec<(TraitsKey, CatalogTraits)>>;

impl Worker {
  pub(crate) fn handle_get_model_catalog(&self) -> CommandResult {
    self.ready_session()?;
    Ok(Some(catalog_snapshot(&self.config.agent_dir)))
  }
}

fn file_identity(path: &Path) -> FileStamp {
  let metadata = std::fs::metadata(path).ok()?;
  Some(FileIdentity {
    dev: metadata.dev(),
    ino: metadata.ino(),
    len: metadata.len(),
    mtime_sec: metadata.mtime(),
    mtime_nsec: metadata.mtime_nsec(),
    ctime_sec: metadata.ctime(),
    ctime_nsec: metadata.ctime_nsec(),
  })
}

fn catalog_files(agent_dir: &Path) -> CatalogFiles {
  CatalogFiles {
    models: file_identity(&agent_dir.join("models.json")),
    refresh: file_identity(&agent_dir.join("models-refresh.json")),
    auth: file_identity(&agent_dir.join("auth.json")),
  }
}

pub(crate) fn catalog_snapshot(agent_dir: &Path) -> Value {
  static CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedCatalog>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
  let observed = catalog_files(agent_dir);
  {
    let cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = cache.get(agent_dir).filter(|entry| entry.files == observed) {
      return entry.snapshot.clone();
    }
  }
  let snapshot = build_catalog_snapshot(agent_dir);
  let after = catalog_files(agent_dir);
  let created_auth = observed.auth.is_none()
    && after.auth.is_some()
    && observed.models == after.models
    && observed.refresh == after.refresh;
  if after == observed || created_auth {
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache.insert(
      agent_dir.to_path_buf(),
      CachedCatalog {
        files: after,
        snapshot: snapshot.clone(),
      },
    );
  }
  snapshot
}

fn build_catalog_snapshot(agent_dir: &Path) -> Value {
  let registry = eukhe_core::providers::models::ModelRegistry::create(
    eukhe_core::providers::auth::AuthStorage::create(agent_dir),
    agent_dir.join("models.json"),
  );
  let mut available = registry.get_available();
  available.sort_unstable_by_key(|model| &model.provider);
  available.dedup_by(|a, b| a.provider == b.provider);
  let providers = available
    .into_iter()
    .map(|model| Value::String(model.provider.clone()))
    .collect();
  let overlay = eukhe_core::providers::models::refresh::load_overlay(agent_dir);
  catalog_payload(&registry, providers, |provider, id| {
    overlay.account_offer(provider, id)
  })
}

fn traits_hash(model: &Model) -> u64 {
  let mut hasher = DefaultHasher::new();
  model.provider.hash(&mut hasher);
  model.id.as_ref().hash(&mut hasher);
  model.name.as_ref().hash(&mut hasher);
  model.api.as_str().hash(&mut hasher);
  model.base_url.hash(&mut hasher);
  model.reasoning.hash(&mut hasher);
  match &model.thinking_level_map {
    Some(map) => {
      1_u8.hash(&mut hasher);
      map.len().hash(&mut hasher);
      for (level, value) in map {
        level.hash(&mut hasher);
        value.hash(&mut hasher);
      }
    }
    None => 0_u8.hash(&mut hasher),
  }
  hasher.finish()
}

fn catalog_traits(model: &Model, cache: &mut TraitsCache) -> CatalogTraits {
  let entries = cache.entry(traits_hash(model)).or_default();
  if let Some(traits) = entries
    .iter()
    .find(|(key, _)| key.matches(model))
    .map(|(_, traits)| traits.clone())
  {
    return traits;
  }
  let traits = CatalogTraits {
    thinking_levels: json!(eukhe_ai::models::registry_thinking_levels(model)),
    service_tiers: json!(eukhe_ai::quirks::service_tiers(model.into())),
  };
  entries.push((
    TraitsKey {
      provider: model.provider.clone(),
      id: Arc::clone(&model.id),
      name: Arc::clone(&model.name),
      api: model.api.as_str().to_owned(),
      base_url: model.base_url.clone(),
      reasoning: model.reasoning,
      thinking_level_map: model.thinking_level_map.clone(),
    },
    traits.clone(),
  ));
  traits
}

fn catalog_payload(
  registry: &eukhe_core::providers::models::ModelRegistry,
  providers: Vec<Value>,
  offer: impl Fn(&str, &str) -> AccountOffer,
) -> Value {
  static TRAITS: LazyLock<Mutex<TraitsCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));
  let mut entries: Vec<&Model> = registry.get_all().collect();
  entries.sort_by(|a, b| (&a.provider, &a.id).cmp(&(&b.provider, &b.id)));
  let traits = {
    let mut cache = TRAITS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut traits = Vec::with_capacity(entries.len());
    for model in &entries {
      traits.push(catalog_traits(model, &mut cache));
    }
    traits
  };
  let models: Vec<Value> = entries
    .into_iter()
    .zip(traits)
    .map(|(model, traits)| {
      let mut value = serde_json::to_value(model).unwrap_or(Value::Null);
      if let Value::Object(object) = &mut value {
        object.insert("thinkingLevels".to_owned(), traits.thinking_levels);
        object.insert("serviceTiers".to_owned(), traits.service_tiers);
        let account = offer(&model.provider, &model.id);
        if !account.is_not_refreshed() {
          object.insert("account".to_owned(), json!(account));
        }
      }
      value
    })
    .collect();
  Value::Object(serde_json::Map::from_iter([
    ("models".to_owned(), Value::Array(models)),
    ("configuredProviders".to_owned(), Value::Array(providers)),
    ("modelsJsonErrors".to_owned(), json!(registry.diagnostics())),
  ]))
}

#[cfg(test)]
mod tests;
