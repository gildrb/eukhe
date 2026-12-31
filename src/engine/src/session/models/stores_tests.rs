use std::path::Path;

use serde_json::json;

use super::*;
use crate::providers::auth::{AuthCredential, AuthStorageData};

fn store_at(path: &Path) -> AuthJsonCredentialStore {
  AuthJsonCredentialStore::new(Arc::new(AccountBook::new(path)))
}

fn todays_auth_json() -> Value {
  json!({
      "anthropic": {
          "type": "oauth", "access": "sk-ant-oat-old", "refresh": "rt-old",
          "expires": 1_700_000_000_000_u64
      },
      "github-copilot": {
          "type": "oauth", "access": "tid=1", "refresh": "gh-token",
          "expires": 4_102_444_800_000_u64, "enterpriseUrl": "company.ghe.com"
      },
      "openai-codex": {
          "type": "oauth", "access": "codex-access", "refresh": "codex-refresh",
          "expires": 4_102_444_800_000_u64, "accountId": "acct-1"
      },
      "openai": { "type": "api_key", "key": "sk-openai" },
      // An earlier release's entry with a field this build does not
      // read.
      "retired": {
          "type": "api_key", "key": "pit-key",
          "team": { "teamId": "team-1", "name": "Team One" }
      },
      "mcp:linear": {
          "type": "mcp_static_token", "bearer": "lin-token",
          "endpoint": "https://mcp.linear.app"
      },
      "zai": { "type": "api_key", "key": "zai-key" }
  })
}

fn write_json(path: &Path, value: &Value) {
  std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn read_json(path: &Path) -> Map<String, Value> {
  serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn options() -> AuthOperationOptions {
  AuthOperationOptions::default()
}

fn replace_with(next: Option<Credential>) -> ModifyFn {
  Box::new(move |_current| Box::pin(async move { Ok(next) }))
}

#[tokio::test]
async fn credential_store_round_trips_todays_auth_json() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let fixture = todays_auth_json();
  write_json(&path, &fixture);
  let store = store_at(&path);

  let read = |id: &'static str| store.read(id, options());
  assert_eq!(
    read("anthropic").await.unwrap(),
    Some(Credential::OAuth(OAuthCredential::new(
      "rt-old",
      "sk-ant-oat-old",
      1_700_000_000_000.0
    )))
  );
  assert_eq!(
    read("github-copilot").await.unwrap(),
    Some(Credential::OAuth(
      OAuthCredential::new("gh-token", "tid=1", 4_102_444_800_000.0)
        .with_extra("enterpriseUrl", json!("company.ghe.com"))
    ))
  );
  assert_eq!(
    read("openai-codex").await.unwrap(),
    Some(Credential::OAuth(
      OAuthCredential::new("codex-refresh", "codex-access", 4_102_444_800_000.0)
        .with_extra("accountId", json!("acct-1"))
    ))
  );
  assert_eq!(
    read("openai").await.unwrap(),
    Some(Credential::ApiKey(ApiKeyCredential::with_key("sk-openai")))
  );
  assert_eq!(
    read("retired").await.unwrap(),
    Some(Credential::ApiKey(ApiKeyCredential::with_key("pit-key")))
  );
  assert_eq!(read("mcp:linear").await.unwrap(), None);
  assert_eq!(read("missing").await.unwrap(), None);
  assert_eq!(
    store.list(options()).await.unwrap(),
    [
      ("anthropic", AuthType::OAuth),
      ("github-copilot", AuthType::OAuth),
      ("openai-codex", AuthType::OAuth),
      ("openai", AuthType::ApiKey),
      ("retired", AuthType::ApiKey),
      ("zai", AuthType::ApiKey),
    ]
    .map(|(provider_id, kind)| CredentialInfo {
      provider_id: provider_id.to_owned(),
      kind,
    })
  );

  // An OAuth refresh rewrites only its entry, as its one account.
  let refreshed = OAuthCredential::new("rt-new", "sk-ant-oat-new", 1_800_000_000_000.0);
  assert_eq!(
    store
      .modify(
        "anthropic",
        replace_with(Some(Credential::OAuth(refreshed.clone()))),
        options()
      )
      .await
      .unwrap(),
    Some(Credential::OAuth(refreshed))
  );
  let written = read_json(&path);
  let mut expected = fixture.as_object().unwrap().clone();
  expected.insert(
    "anthropic".to_owned(),
    json!({ "accounts": [{
                "type": "oauth", "refresh": "rt-new", "access": "sk-ant-oat-new",
                "expires": 1_800_000_000_000_u64
            }] }),
  );
  assert_eq!(written, expected);
  assert_eq!(
    AuthStorageData(written).credential("anthropic"),
    Some(AuthCredential::Oauth {
      access: "sk-ant-oat-new".to_owned(),
      refresh: Some("rt-new".to_owned()),
      expires: 1_800_000_000_000,
      account_id: None,
      enterprise_url: None,
      endpoint: None,
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
    })
  );

  // Re-saving that key drops the field this build does not read.
  let retired = store.read("retired", options()).await.unwrap();
  store
    .modify("retired", replace_with(retired), options())
    .await
    .unwrap();
  assert_eq!(
    read_json(&path)["retired"],
    json!({ "accounts": [{ "type": "api_key", "key": "pit-key", "identity": "key" }] })
  );

  // `None` leaves the entry and resolves the current credential.
  assert_eq!(
    store
      .modify("openai", replace_with(None), options())
      .await
      .unwrap(),
    Some(Credential::ApiKey(ApiKeyCredential::with_key("sk-openai")))
  );

  store.delete("openai", options()).await.unwrap();
  let written = read_json(&path);
  assert!(!written.contains_key("openai"));
  assert_eq!(written["mcp:linear"], fixture["mcp:linear"]);
}

#[tokio::test]
async fn discovery_reads_one_revision_without_pinning_the_next_login() -> Result<(), Thrown> {
  let dir = tempfile::tempdir().map_err(eukhe_ai::utils::diagnostics::thrown)?;
  let path = dir.path().join("auth.json");
  write_json(&path, &todays_auth_json());
  let store = store_at(&path);
  let discover = || {
    store
      .for_discovery()
      .ok_or_else(|| thrown("missing discovery store".to_owned()))
  };
  let current = discover()?;
  let openai = current.read("openai", options()).await?;
  assert_eq!(
    openai,
    Some(Credential::ApiKey(ApiKeyCredential::with_key("sk-openai")))
  );
  write_json(
    &path,
    &json!({"zai": {"type": "api_key", "key": "replacement"}}),
  );
  assert_eq!(
    current.read("zai", options()).await?,
    Some(Credential::ApiKey(ApiKeyCredential::with_key("zai-key")))
  );
  assert_eq!(store.read("openai", options()).await?, None);
  let next = discover()?;
  assert_eq!(next.read("openai", options()).await?, None);
  assert_eq!(
    next.read("zai", options()).await?,
    Some(Credential::ApiKey(ApiKeyCredential::with_key(
      "replacement"
    )))
  );
  Ok(())
}

#[tokio::test]
async fn credential_store_keeps_a_concurrent_writers_newer_credential() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  write_json(&path, &todays_auth_json());
  let store = store_at(&path);
  let peer_path = path.clone();
  let modify: ModifyFn = Box::new(move |_current| {
    Box::pin(async move {
      // A peer process refreshes while this refresh runs.
      update_document(&FileAuthStorageBackend::new(&peer_path), |_| {
        let peer = json!({
            "type": "oauth", "access": "peer-access", "refresh": "peer-refresh",
            "expires": 1_900_000_000_000_u64
        });
        (Some(config::Edit::Set("anthropic".to_owned(), peer)), ())
      })
      .unwrap();
      Ok(Some(Credential::OAuth(OAuthCredential::new(
        "mine-refresh",
        "mine-access",
        1_800_000_000_000.0,
      ))))
    })
  });
  let peer = OAuthCredential::new("peer-refresh", "peer-access", 1_900_000_000_000.0);
  assert_eq!(
    store.modify("anthropic", modify, options()).await.unwrap(),
    Some(Credential::OAuth(peer.clone()))
  );
  assert_eq!(
    store.read("anthropic", options()).await.unwrap(),
    Some(Credential::OAuth(peer))
  );
}

#[tokio::test]
async fn request_refresh_never_adopts_or_overwrites_a_different_login() -> Result<(), Thrown> {
  use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};

  const PROVIDER: &str = "openai-codex";
  let dir = tempfile::tempdir().map_err(eukhe_ai::utils::diagnostics::thrown)?;
  let path = dir.path().join("auth.json");
  let first = OAuthCredential::new("rt-a", "access-a", 1.0).with_extra("email", json!("a"));
  let second = OAuthCredential::new("rt-b", "access-b", 1.0).with_extra("email", json!("b"));
  write_json(&path, &json!({(PROVIDER): {"accounts": [first, second]}}));
  let book = Arc::new(AccountBook::new(&path));
  book.pin(PROVIDER, "a");
  let store = AuthJsonCredentialStore::new(Arc::clone(&book));
  let model = faux_provider(RegisterFauxProviderOptions {
    provider: Some(PROVIDER.to_owned()),
    ..RegisterFauxProviderOptions::default()
  })
  .get_model();
  let request = store
    .for_request(&model)
    .ok_or_else(|| thrown("expected a scoped store".to_owned()))?;
  let original = request.read(PROVIDER, options()).await?;
  assert_eq!(original, Some(Credential::OAuth(first)));
  assert_eq!(request.account().as_deref(), Some("a"));

  book.pin(PROVIDER, "b");
  assert_eq!(request.read(PROVIDER, options()).await?, original);
  let peer_path = path.clone();
  let remaining = json!({(PROVIDER): {"accounts": [second]}});
  let refresh: ModifyFn = Box::new(move |current| {
    Box::pin(async move {
      assert_eq!(current, original);
      write_json(&peer_path, &remaining);
      Ok(Some(Credential::OAuth(OAuthCredential::new(
        "new", "new-a", 2.0,
      ))))
    })
  });
  assert_eq!(request.modify(PROVIDER, refresh, options()).await?, None);
  assert_eq!(request.read(PROVIDER, options()).await?, None);
  let removed = AuthJsonCredentialStore::for_account(book, Arc::from("a"));
  let stale = replace_with(Some(Credential::OAuth(OAuthCredential::new(
    "rt", "a", 3.0,
  ))));
  assert_eq!(removed.modify(PROVIDER, stale, options()).await?, None);
  assert_eq!(read_json(&path)[PROVIDER], json!({"accounts": [second]}));
  Ok(())
}

/// Regression (`AttentionMeasure` re-measure, six processes on one
/// auth.json): stores over one document, one per process, that find
/// its OAuth credential expired at once refresh it once. Each other
/// store waits for the refresh lock, re-reads the document, finds the
/// fresh token and serves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_refreshers_of_one_document_refresh_once() {
  use std::sync::atomic::{AtomicUsize, Ordering};
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  write_json(&path, &todays_auth_json());
  let refreshes = Arc::new(AtomicUsize::new(0));
  let fresh = OAuthCredential::new("rt-new", "sk-ant-oat-new", 4_102_444_800_000.0);
  let processes: Vec<_> = (0..6)
    .map(|_| {
      let store = store_at(&path);
      let refreshes = Arc::clone(&refreshes);
      let fresh = fresh.clone();
      tokio::spawn(async move {
        let refresh: ModifyFn = Box::new(move |current| {
          Box::pin(async move {
            let Some(Credential::OAuth(current)) = current else {
              return Ok(None);
            };
            if current.expires > 1_800_000_000_000.0 {
              return Ok(None);
            }
            refreshes.fetch_add(1, Ordering::SeqCst);
            // The token fetch's network round trip.
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            Ok(Some(Credential::OAuth(fresh)))
          })
        });
        store.modify("anthropic", refresh, options()).await
      })
    })
    .collect();
  for process in processes {
    assert_eq!(
      process.await.unwrap().unwrap(),
      Some(Credential::OAuth(fresh.clone()))
    );
  }
  assert_eq!(refreshes.load(Ordering::SeqCst), 1);
}

/// A refresh that failed keeps the stored login (the provider
/// runtime's login watch answers the stored credential): nothing is
/// written, so a shared document is not rewritten by every request of
/// a run whose login expired.
#[tokio::test]
async fn an_unchanged_credential_is_not_written_back() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  write_json(&path, &todays_auth_json());
  let before = std::fs::read_to_string(&path).unwrap();
  let keep: ModifyFn = Box::new(|current| Box::pin(async move { Ok(current) }));
  let kept = store_at(&path)
    .modify("anthropic", keep, options())
    .await
    .unwrap();
  assert_eq!(
    (kept.is_some(), std::fs::read_to_string(&path).unwrap()),
    (true, before)
  );
}

#[tokio::test]
async fn an_oauth_entry_without_a_refresh_token_is_invalid() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  write_json(
    &path,
    &json!({ "xai": { "type": "oauth", "access": "a", "refresh": null, "expires": 1 } }),
  );
  let error = store_at(&path).read("xai", options()).await.unwrap_err();
  assert!(
    error
      .to_string()
      .starts_with("Invalid auth.json credential for provider \"xai\""),
    "{error}"
  );
}

#[test]
fn update_document_refuses_an_unreadable_or_invalid_document() {
  use std::os::unix::fs::PermissionsExt;
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  let add_b = |_: &Map<String, Value>| {
    let entry = json!({ "type": "api_key", "key": "kb" });
    (Some(config::Edit::Set("b".to_owned(), entry)), ())
  };
  // Invalid JSON: refused, the file is unchanged.
  let broken = r#"{ "a": { "type": "api_key", "key": "ka" },"#;
  std::fs::write(&path, broken).unwrap();
  assert_eq!(
    (
      update_document(&backend, add_b).is_err(),
      std::fs::read_to_string(&path).unwrap()
    ),
    (true, broken.to_owned())
  );
  // An unreadable file: refused with the read error, the file is
  // unchanged.
  let document = r#"{ "a": { "type": "api_key", "key": "ka" } }"#;
  std::fs::write(&path, document).unwrap();
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
  let Err(read_error) = std::fs::read(&path) else {
    eprintln!("skipped: this user (root) can read a 000 file");
    return;
  };
  let result = update_document(&backend, add_b).map_err(|error| error.to_string());
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
  assert_eq!(
    (result, std::fs::read_to_string(&path).unwrap()),
    (
      Err(format!("Failed to read {}: {read_error}", path.display())),
      document.to_owned()
    )
  );
}
