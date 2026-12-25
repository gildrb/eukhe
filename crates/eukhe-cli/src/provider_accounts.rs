use std::path::Path;

use eukhe_core::auth::{Account, AccountSelector, AuthStorage};
use eukhe_daemon::limits_text::LocalClock;
use eukhe_tui::provider_auth::{AccountRow, ProviderAccounts, ProviderAuthOutcome};
use serde_json::{json, Value};

/// The prefix of an MCP server's entry: one credential, never accounts.
const MCP_PREFIX: &str = "mcp:";

/// Each provider's stored accounts, sorted by provider id; MCP servers
/// and providers without an account are left out.
pub(crate) fn stored_accounts(auth: &AuthStorage) -> Vec<(String, Vec<Account>)> {
  let data = auth.get_all();
  let mut stored: Vec<(String, Vec<Account>)> = auth
    .list()
    .into_iter()
    .filter(|provider| !provider.starts_with(MCP_PREFIX))
    .map(|provider| {
      let accounts = data.accounts(&provider);
      (provider, accounts)
    })
    .filter(|(_, accounts)| !accounts.is_empty())
    .collect();
  stored.sort_by(|(left, _), (right, _)| left.cmp(right));
  stored
}

/// The listing rows of `stored`: each account's label, and while its limit
/// lasts at `now_ms`, the local time it resets.
pub(crate) fn listing(
  stored: &[(String, Vec<Account>)],
  now_ms: u64,
  clock: LocalClock<'_>,
) -> Vec<ProviderAccounts> {
  stored
    .iter()
    .map(|(provider, accounts)| ProviderAccounts {
      provider: provider.clone(),
      accounts: accounts
        .iter()
        .enumerate()
        .map(|(at, account)| AccountRow {
          identity: account.identity.clone(),
          label: account.label(at + 1),
          limited_until: account
            .limited_until_ms
            .filter(|until| *until > now_ms)
            .map(|until| {
              eukhe_daemon::limits_text::local_when(until, now_ms, clock)
                .unwrap_or_else(|| eukhe_daemon::util::iso_from_unix_ms(until))
            }),
        })
        .collect(),
    })
    .collect()
}

/// The JSON listing: `{"providers":[{"provider", "accounts":[{"place",
/// "identity", "limitedUntilMs"}]}]}`.
pub(crate) fn listing_json(stored: &[(String, Vec<Account>)]) -> Value {
  let providers: Vec<Value> = stored
    .iter()
    .map(|(provider, accounts)| {
      let accounts: Vec<Value> = accounts
        .iter()
        .enumerate()
        .map(|(at, account)| {
          json!({
              "place": at + 1,
              "identity": account.identity,
              "limitedUntilMs": account.limited_until_ms,
          })
        })
        .collect();
      json!({ "provider": provider, "accounts": accounts })
    })
    .collect();
  json!({ "providers": providers })
}

/// `1. a@x.com, 2. b@y.com`.
fn numbered(accounts: &[Account]) -> String {
  accounts
    .iter()
    .enumerate()
    .map(|(at, account)| format!("{}. {}", at + 1, account.label(at + 1)))
    .collect::<Vec<_>>()
    .join(", ")
}

/// Remove one stored account of `provider` (blocking: the auth store's
/// file lock): the one `account` names (a place from 1 or an identity);
/// without one, the provider's only account, or an MCP server's
/// credential. Several accounts and none named, or a name no account has,
/// answer the error that lists them.
pub(crate) fn logout(
  agent_dir: &Path,
  provider: &str,
  account: Option<&str>,
) -> ProviderAuthOutcome {
  let mut auth = AuthStorage::create(agent_dir);
  if let Some(error) = auth.load_error() {
    return ProviderAuthOutcome::Error(format!(
      "Logout failed: {} could not be loaded: {error}",
      agent_dir.join(eukhe_core::auth::AUTH_FILE_NAME).display()
    ));
  }
  if let Some(server) = provider.strip_prefix(MCP_PREFIX) {
    if !auth.has(provider) {
      return ProviderAuthOutcome::Error(format!("{provider} has no stored credential."));
    }
    return auth.remove(provider).map_or_else(
      |error| ProviderAuthOutcome::Error(format!("Logout failed: {error}")),
      |()| ProviderAuthOutcome::Status(format!("Logged out of {server}.")),
    );
  }
  let accounts = auth.get_all().accounts(provider);
  if accounts.is_empty() {
    return ProviderAuthOutcome::Error(format!("{provider} has no stored accounts."));
  }
  let named = account.map(str::trim).filter(|text| !text.is_empty());
  let selector = match named {
    Some(text) => AccountSelector::parse(text),
    None if accounts.len() == 1 => AccountSelector::Place(1),
    None => {
      return ProviderAuthOutcome::Error(format!(
        "{provider} has {} accounts: {}. Name one by its number or identity.",
        accounts.len(),
        numbered(&accounts)
      ));
    }
  };
  match auth.remove_account(provider, &selector) {
    Ok(Some(label)) => ProviderAuthOutcome::Status(format!(
      "Removed {label} from {provider} ({} left).",
      auth.get_all().accounts(provider).len()
    )),
    Ok(None) => ProviderAuthOutcome::Error(format!(
      "{provider} has no account {}. Its accounts: {}.",
      named.unwrap_or_default(),
      numbered(&accounts)
    )),
    Err(error) => ProviderAuthOutcome::Error(format!("Logout failed: {error}")),
  }
}

#[cfg(test)]
#[path = "provider_accounts_tests.rs"]
mod tests;
