use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::auth::{oauth, OAuthCredential};
use eukhe_ai::models::Models;
use eukhe_ai::types::RequestAccount;
use eukhe_bend::rules::account::{self as rules, Choice, Mark};
use eukhe_bend::rules::config;
use eukhe_bend::{expect_core, Entry};
use eukhe_types::pi_ai::AssistantMessage;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::park::{is_quota_block_failure, quota_failure_reset_ms};
use super::stores::AuthJsonCredentialStore;
use crate::execution::rlm::now_millis;

use crate::providers::auth::accounts::{
  accounts_of, entry_of, keeps_accounts, with_limit, Account,
};
use crate::providers::auth::{
  edit_storage_data, parse_storage_data, AuthStorageBackend, FileAuthStorageBackend,
};
use crate::providers::models::refresh::routes::ModelRoutes;

#[derive(Default)]
pub(super) struct AccountRoute {
  pub account: RequestAccount,
  pub rejected: Vec<Arc<str>>,
  quota_hops: usize,
}

pub(super) enum AccountStep {
  Go {
    from: String,
    identity: Arc<str>,
    to: String,
    delay_ms: u64,
  },
  Quota {
    until_ms: u64,
  },
  Login,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountFailure {
  Limit { until_ms: u64 },
  Login,
  Unsupported,
}

impl AccountFailure {
  pub(super) fn of(message: &AssistantMessage, wait_cap_ms: u64) -> Option<Self> {
    if super::backups::unsupported_model(message) {
      return Some(Self::Unsupported);
    }
    let login = message
      .diagnostics
      .iter()
      .flatten()
      .any(|diagnostic| diagnostic.kind.as_str() == super::provider::LOGIN_EXPIRED_DIAGNOSTIC)
      || message.error_message.as_deref().is_some_and(|error| {
        error.contains(crate::providers::models::registry::LOGIN_EXPIRED_REPORT)
      });
    if login {
      return Some(Self::Login);
    }
    is_quota_block_failure(message).then(|| Self::Limit {
      until_ms: now_millis().saturating_add(quota_failure_reset_ms(message).unwrap_or(wait_cap_ms)),
    })
  }
}

pub struct AccountBook {
  backend: Arc<FileAuthStorageBackend>,
  pins: Mutex<HashMap<String, String>>,
  dead: Mutex<HashSet<(String, String)>>,
  pub(super) routes: ModelRoutes,
}

impl AccountBook {
  #[must_use]
  pub fn new(auth_path: impl Into<std::path::PathBuf>) -> Self {
    let path = auth_path.into();
    Self {
      routes: ModelRoutes::new(path.parent().unwrap_or_else(|| std::path::Path::new("."))),
      backend: Arc::new(FileAuthStorageBackend::new(path)),
      pins: Mutex::new(HashMap::new()),
      dead: Mutex::new(HashSet::new()),
    }
  }
  pub(crate) fn bind(self: &Arc<Self>, models: &Models, identity: Arc<str>) -> Models {
    models.with_credentials(Arc::new(AuthJsonCredentialStore::for_account(
      Arc::clone(self),
      identity,
    )))
  }

  pub(super) fn for_model<'a>(
    &self,
    provider: &str,
    model: &str,
    accounts: &'a [Account],
  ) -> Option<&'a Account> {
    if accounts.len() < 2 {
      return accounts.first();
    }
    let now = now_millis();
    let eligible = |account: &&Account| {
      account.limited_until_ms.is_none_or(|until| until <= now)
        && !self.is_dead(provider, &account.identity)
    };
    let pinned = self.pinned(provider);
    let selected = self
      .routes
      .preferred(provider, model, accounts)
      .filter(eligible)
      .or_else(|| {
        accounts
          .iter()
          .find(|a| Some(&a.identity) == pinned.as_ref())
          .filter(eligible)
      })
      .or_else(|| match self.choose(provider, accounts, &[], now, 0, 0) {
        Choice::Use(at) | Choice::Quota { at, .. } | Choice::Hold { at, .. } => place(accounts, at),
        Choice::Login => accounts.first(),
      })?;
    if Some(&selected.identity) != pinned.as_ref() {
      self.pin(provider, &selected.identity);
    }
    Some(selected)
  }

  pub(super) fn backend(&self) -> &Arc<FileAuthStorageBackend> {
    &self.backend
  }

  #[must_use]
  pub fn accounts(&self, provider: &str) -> Vec<Account> {
    if !keeps_accounts(provider) {
      return Vec::new();
    }
    self
      .backend
      .read()
      .ok()
      .and_then(|content| parse_storage_data(content.as_deref()).ok())
      .and_then(|document| {
        document
          .0
          .get(provider)
          .map(|entry| accounts_of(provider, entry))
      })
      .unwrap_or_default()
  }

  #[must_use]
  pub fn pinned(&self, provider: &str) -> Option<String> {
    self
      .pins
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(provider)
      .cloned()
  }

  pub fn pin(&self, provider: &str, identity: &str) {
    self
      .pins
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(provider.to_owned(), identity.to_owned());
  }

  #[must_use]
  pub fn pins(&self) -> std::collections::BTreeMap<String, String> {
    self
      .pins
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .map(|(provider, identity)| (provider.clone(), identity.clone()))
      .collect()
  }

  #[must_use]
  pub fn current(&self, provider: &str, accounts: &[Account]) -> Option<Account> {
    let pinned = self.pinned(provider);
    accounts
      .iter()
      .find(|account| Some(&account.identity) == pinned.as_ref())
      .or_else(|| accounts.first())
      .cloned()
  }

  pub(super) fn current_identity(&self, provider: &str, accounts: &[Account]) -> String {
    self
      .current(provider, accounts)
      .map_or_default(|account| account.identity)
  }

  pub(super) fn oauth_identity(&self, provider: &str, credential: &OAuthCredential) -> String {
    // Refresh can drop claims that were part of the identity at login.
    let mut identities = self.accounts(provider).into_iter().filter_map(|account| {
      OAuthCredential::deserialize(Value::Object(account.credential))
        .is_ok_and(|stored| &stored == credential)
        .then_some(account.identity)
    });
    identities
      .next()
      .filter(|first| identities.all(|identity| identity == *first))
      .unwrap_or_else(|| oauth::oauth_identity(provider, credential))
  }

  pub(super) fn is_dead(&self, provider: &str, identity: &str) -> bool {
    self
      .dead
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .contains(&(provider.to_owned(), identity.to_owned()))
  }

  pub(super) fn revive(&self, provider: &str, identity: &str) {
    self
      .dead
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(&(provider.to_owned(), identity.to_owned()));
  }

  pub fn stick(&self, provider: &str, accounts: &[Account], now_ms: u64) {
    if accounts.len() < 2 || self.pinned(provider).is_some() {
      return;
    }
    match self.choose(provider, accounts, &[], now_ms, 0, 0) {
      Choice::Use(at) | Choice::Quota { at, .. } | Choice::Hold { at, .. } => {
        if let Some(account) = place(accounts, at) {
          self.pin(provider, &account.identity);
        }
      }
      Choice::Login => {}
    }
  }

  pub(super) fn step(
    &self,
    provider: &str,
    route: &mut AccountRoute,
    failure: AccountFailure,
    now_ms: u64,
    cap_ms: u64,
    waits: u64,
  ) -> Option<AccountStep> {
    let bound = match &route.account {
      RequestAccount::Explicit => return None,
      RequestAccount::Stored(identity) => Some(Arc::clone(identity)),
      RequestAccount::Untracked => self.pinned(provider).map(Arc::from),
    };
    let mut accounts = self.accounts(provider);
    if accounts.len() < 2 {
      return None;
    }
    let at = match bound.as_deref() {
      Some(identity) => accounts.iter().position(|a| a.identity == identity)?,
      None => 0,
    };
    let failed = &mut accounts[at];
    let from = failed.label(at + 1);
    match failure {
      AccountFailure::Limit { until_ms } => {
        self.store_limit(provider, &failed.identity, until_ms);
        failed.limited_until_ms = Some(until_ms.max(now_ms.saturating_add(1)));
        route.quota_hops += 1;
      }
      AccountFailure::Login => {
        self
          .dead
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .insert((provider.to_owned(), failed.identity.clone()));
      }
      AccountFailure::Unsupported => route.rejected.push(Arc::from(failed.identity.as_str())),
    }
    let (to, delay_ms) =
      match self.choose(provider, &accounts, &route.rejected, now_ms, cap_ms, waits) {
        Choice::Use(_) if route.quota_hops >= accounts.len() => {
          return Some(AccountStep::Quota { until_ms: now_ms });
        }
        Choice::Use(at) => (at, 0),
        Choice::Hold { at, until_ms } => {
          route.quota_hops = 0;
          (at, until_ms.saturating_sub(now_ms))
        }
        Choice::Quota { at, until_ms } => {
          self.pin(provider, &place(&accounts, at)?.identity);
          return Some(AccountStep::Quota { until_ms });
        }
        Choice::Login if route.rejected.is_empty() => return Some(AccountStep::Login),
        Choice::Login => return None,
      };
    let next = place(&accounts, to)?;
    Some(AccountStep::Go {
      from,
      identity: Arc::from(next.identity.as_str()),
      to: next.label(usize::try_from(to).ok()? + 1),
      delay_ms,
    })
  }

  fn choose(
    &self,
    provider: &str,
    accounts: &[Account],
    rejected: &[Arc<str>],
    now_ms: u64,
    cap_ms: u64,
    waits: u64,
  ) -> Choice {
    let dead = self.dead.lock().unwrap_or_else(PoisonError::into_inner);
    let marks: Vec<Mark> = accounts
      .iter()
      .map(|account| {
        if rejected.iter().any(|id| id.as_ref() == account.identity)
          || dead.contains(&(provider.to_owned(), account.identity.clone()))
        {
          Mark::Dead
        } else {
          account
            .limited_until_ms
            .map_or(Mark::Free, |until_ms| Mark::Until { until_ms })
        }
      })
      .collect();
    drop(dead);
    expect_core(Entry::Account, rules::choose(now_ms, cap_ms, waits, &marks))
  }

  fn store_limit(&self, provider: &str, identity: &str, until_ms: u64) {
    let written = self.backend.with_lock(&mut |current| {
      let data = edit_storage_data(current.as_deref(), |document| {
        let entry = document.0.get(provider)?;
        let accounts = with_limit(accounts_of(provider, entry), identity, until_ms);
        Some(config::Edit::Set(provider.to_owned(), entry_of(&accounts)))
      })?;
      let content = data
        .map(|data| serde_json::to_string_pretty(&data.0))
        .transpose()?;
      Ok(((), content))
    });
    if let Err(error) = written {
      tracing::warn!(%error, provider, "the account's usage limit was not stored");
    }
  }
}

fn place(accounts: &[Account], at: u64) -> Option<&Account> {
  usize::try_from(at).ok().and_then(|at| accounts.get(at))
}

pub(super) fn read_credential(
  book: &AccountBook,
  provider: &str,
  entry: &Value,
) -> Option<(String, Map<String, Value>)> {
  if !keeps_accounts(provider) {
    return entry
      .as_object()
      .map(|object| (String::new(), object.clone()));
  }
  let accounts = accounts_of(provider, entry);
  book.stick(provider, &accounts, crate::execution::rlm::now_millis());
  book
    .current(provider, &accounts)
    .map(|account| (account.identity, account.credential))
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
