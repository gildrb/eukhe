use super::*;

struct ScriptedEnv(HashMap<String, String>);

impl EnvCredentialSource for ScriptedEnv {
  fn key_names(&self, provider: &str) -> Option<Vec<String>> {
    let scripted: eukhe_types::pi_ai::ProviderEnv = self
      .0
      .iter()
      .map(|(name, value)| (name.clone(), value.clone()))
      .collect();
    let names = eukhe_ai::env_api_keys::find_env_keys(provider, Some(&scripted))?
      .into_iter()
      .filter(|name| self.0.get(name).is_some_and(|value| !value.is_empty()))
      .collect::<Vec<_>>();
    (!names.is_empty()).then_some(names)
  }

  fn api_key(&self, provider: &str) -> Option<String> {
    let first = self.key_names(provider)?.into_iter().next()?;
    self.0.get(&first).cloned().filter(|v| !v.is_empty())
  }

  fn ambient_identity_material(&self, provider: &str) -> String {
    format!("{provider}:scripted-ambient")
  }
}

fn storage_with(data: &serde_json::Value) -> AuthStorage {
  storage_with_env(data, ScriptedEnv(HashMap::new()))
}

fn storage_with_env(data: &serde_json::Value, env: ScriptedEnv) -> AuthStorage {
  let data = AuthStorageData(data.as_object().cloned().unwrap_or_default());
  AuthStorage::in_memory_with_env(&data, Arc::new(NoOAuth), Arc::new(env))
}

#[test]
fn runtime_override_wins() {
  let mut auth = storage_with(&serde_json::json!({
      "anthropic": { "type": "api_key", "key": "stored-key" }
  }));
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("stored-key"));
  auth.set_runtime_api_key("anthropic", "runtime-key".to_string());
  assert_eq!(
    auth.get_api_key("anthropic").as_deref(),
    Some("runtime-key")
  );
  auth.remove_runtime_api_key("anthropic");
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("stored-key"));
}

#[test]
fn stale_marking_skips_source_and_clears() {
  let mut auth = storage_with(&serde_json::json!({
      "anthropic": { "type": "api_key", "key": "sk-stale" }
  }));
  assert!(auth.mark_auth_stale("anthropic"));
  assert_eq!(auth.get_api_key("anthropic"), None);
  let status = auth.get_auth_status("anthropic");
  assert_eq!(status.source, Some(AuthSource::Stale));
  auth.clear_auth_stale("anthropic");
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("sk-stale"));
}

#[test]
fn candidate_memos_supersede_exactly_when_material_changes() {
  let mut auth = storage_with_env(
    &serde_json::json!({}),
    ScriptedEnv(HashMap::from([(
      "ANTHROPIC_API_KEY".to_string(),
      "sk-one".to_string(),
    )])),
  );
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("sk-one"));
  assert!(auth.mark_auth_stale("anthropic"));
  assert_eq!(
    auth.get_api_key("anthropic"),
    None,
    "the marked value is gated"
  );
  auth.env_credentials = Arc::new(ScriptedEnv(HashMap::from([(
    "ANTHROPIC_API_KEY".to_string(),
    "sk-two".to_string(),
  )])));
  assert_eq!(
    auth.get_api_key("anthropic").as_deref(),
    Some("sk-two"),
    "the memo must not serve the superseded candidate"
  );
  auth.env_credentials = Arc::new(ScriptedEnv(HashMap::from([(
    "ANTHROPIC_API_KEY".to_string(),
    "sk-one".to_string(),
  )])));
  assert_eq!(auth.get_api_key("anthropic"), None);
  auth.clear_auth_stale("anthropic");
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("sk-one"));
  let mut auth = storage_with(&serde_json::json!({
      "anthropic": { "type": "api_key", "key": "sk-old" }
  }));
  assert!(auth.mark_auth_stale("anthropic"));
  auth
    .set(
      "anthropic",
      AuthCredential::ApiKey {
        key: "sk-new".into(),
      },
    )
    .unwrap();
  assert!(
    auth.has_auth("anthropic"),
    "the replaced credential is not the stale-marked material"
  );
}

#[test]
fn set_and_remove_credentials() {
  let mut auth = storage_with(&serde_json::json!({}));
  auth
    .set(
      "anthropic",
      AuthCredential::ApiKey {
        key: "sk-ant".into(),
      },
    )
    .unwrap();
  assert!(auth.has("anthropic"));
  assert!(auth.has_auth("anthropic"));
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("sk-ant"));
  auth.logout("anthropic").unwrap();
  assert!(!auth.has("anthropic"));
  assert_eq!(auth.get_api_key("anthropic"), None);
}

#[test]
fn command_keys_resolve() {
  let mut auth = storage_with(&serde_json::json!({
      "anthropic": { "type": "api_key", "key": "!echo cmd-key" }
  }));
  assert_eq!(auth.get_api_key("anthropic").as_deref(), Some("cmd-key"));
}

#[test]
fn fallback_resolver_last_resort() {
  let mut auth = storage_with(&serde_json::json!({}));
  auth.set_fallback_resolver(Arc::new(|provider| {
    (provider == "custom").then(|| "fb-key".to_string())
  }));
  assert_eq!(auth.get_api_key("custom").as_deref(), Some("fb-key"));
}

fn file_state(path: &std::path::Path) -> (Vec<u8>, u32) {
  use std::os::unix::fs::PermissionsExt;
  let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
  std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
  let bytes = std::fs::read(path).unwrap();
  std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
  (bytes, mode)
}

fn api_key(key: &str) -> AuthCredential {
  AuthCredential::ApiKey {
    key: key.to_owned(),
  }
}

#[test]
fn set_over_an_unreadable_auth_file_is_refused_and_writes_nothing() {
  use std::os::unix::fs::PermissionsExt;
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let document = r#"{ "a": { "type": "api_key", "key": "ka" } }"#;
  std::fs::write(&path, document).unwrap();
  let mut auth = AuthStorage::create(dir.path());
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
  let Err(read_error) = std::fs::read(&path) else {
    eprintln!("skipped: this user (root) can read a 000 file");
    return;
  };
  let before = file_state(&path);
  let result = auth
    .set("b", api_key("kb"))
    .map_err(|error| error.to_string());
  assert_eq!(
    (result, file_state(&path)),
    (
      Err(format!(
        "Failed to write {}: Failed to read {}: {read_error}",
        path.display(),
        path.display()
      )),
      before,
    )
  );
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  std::fs::write(&path, document).unwrap();
  std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
  let before = file_state(&path);
  let mut auth = AuthStorage::create(dir.path());
  let load_error = format!("Failed to read {}: {read_error}", path.display());
  assert_eq!(
    auth.load_error().map(ToString::to_string),
    Some(load_error.clone())
  );
  assert_eq!(
    (
      auth.remove("a").map_err(|error| error.to_string()),
      file_state(&path)
    ),
    (
      Err(format!(
        "Failed to write {}: the document failed to load: {load_error}",
        path.display()
      )),
      before,
    )
  );
}

#[test]
fn set_over_an_invalid_auth_file_is_refused_and_writes_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let broken = r#"{ "a": { "type": "api_key", "key": "ka" },"#;
  let parse_error = serde_json::from_str::<serde_json::Value>(broken)
    .unwrap_err()
    .to_string();
  let mut auth = AuthStorage::create(dir.path());
  std::fs::write(&path, broken).unwrap();
  let before = file_state(&path);
  assert_eq!(
    (
      auth
        .set("b", api_key("kb"))
        .map_err(|error| error.to_string()),
      file_state(&path)
    ),
    (
      Err(format!("Failed to write {}: {parse_error}", path.display())),
      before.clone(),
    )
  );
  let mut auth = AuthStorage::create(dir.path());
  assert_eq!(
    (
      auth
        .set("b", api_key("kb"))
        .map_err(|error| error.to_string()),
      file_state(&path)
    ),
    (
      Err(format!(
        "Failed to write {}: the document failed to load: {parse_error}",
        path.display()
      )),
      before,
    )
  );
}

#[test]
fn set_keeps_every_other_credential_as_read() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let a = serde_json::json!({ "type": "api_key", "key": "ka", "note": "kept as is" });
  let c = serde_json::json!({
      "type": "oauth", "access": "ac", "refresh": "rc", "expires": 7, "extra": [1, 2]
  });
  std::fs::write(
    &path,
    serde_json::to_string(&serde_json::json!({ "a": a, "c": c })).unwrap(),
  )
  .unwrap();
  let mut auth = AuthStorage::create(dir.path());
  auth.set("b", api_key("kb")).unwrap();
  let written: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
  assert_eq!(
    written,
    serde_json::json!({
        "a": { "accounts": [{
            "type": "api_key", "key": "ka", "note": "kept as is", "identity": "key"
        }] },
        "b": { "accounts": [{ "type": "api_key", "key": "kb", "identity": "key" }] },
        "c": { "accounts": [c] },
    })
  );
}

struct CountingOAuth {
  calls: std::sync::atomic::AtomicUsize,
  delay_ms: u64,
}

impl CountingOAuth {
  fn fetched_credential() -> AuthCredential {
    AuthCredential::Oauth {
      access: "fetched-access".into(),
      refresh: Some("fetched-refresh".into()),
      expires: now_epoch_ms() + 3_600_000,
      account_id: None,
      enterprise_url: None,
      endpoint: None,
      token_endpoint: None,
      client_id: None,
      resource: None,
      issuer: None,
    }
  }
}

impl OAuthIntegration for CountingOAuth {
  fn refresh(
    &self,
    _provider: &str,
    _credentials: &AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if self.delay_ms > 0 {
      std::thread::sleep(std::time::Duration::from_millis(self.delay_ms));
    }
    Ok(Self::fetched_credential())
  }
}

fn oauth_credential(access: &str, expires: i64) -> AuthCredential {
  AuthCredential::Oauth {
    access: access.into(),
    refresh: Some("test-refresh".into()),
    expires,
    account_id: None,
    enterprise_url: None,
    endpoint: None,
    token_endpoint: None,
    client_id: None,
    resource: None,
    issuer: None,
  }
}

fn expired_oauth(access: &str) -> AuthCredential {
  oauth_credential(access, 1000)
}

fn storage_over_backend_with(
  oauth: Arc<dyn OAuthIntegration>,
  provider: &str,
  credential: &AuthCredential,
) -> (AuthStorage, Arc<dyn AuthStorageBackend>) {
  let backend: Arc<dyn AuthStorageBackend> =
    Arc::new(crate::auth::storage::InMemoryAuthStorageBackend::default());
  let mut data = AuthStorageData::default();
  data.insert(provider, credential);
  let seed = serde_json::to_string_pretty(&data.0).unwrap_or_default();
  backend
    .with_lock(&mut |current| {
      let _ = current;
      Ok(((), Some(seed.clone())))
    })
    .ok();
  (
    AuthStorage::from_storage(Arc::clone(&backend), oauth),
    backend,
  )
}

#[test]
fn an_unexpired_oauth_credential_serves_without_a_fetch() {
  let oauth = Arc::new(CountingOAuth {
    calls: std::sync::atomic::AtomicUsize::new(0),
    delay_ms: 0,
  });
  let (mut auth, _backend) = storage_over_backend_with(
    oauth.clone(),
    "x-fast",
    &oauth_credential("live-access", now_epoch_ms() + 3_600_000),
  );
  assert_eq!(auth.get_api_key("x-fast").as_deref(), Some("live-access"));
  assert_eq!(
    oauth.calls.load(std::sync::atomic::Ordering::SeqCst),
    0,
    "the unexpired credential serves without a token fetch"
  );
}

#[test]
fn the_token_fetch_holds_no_document_lock_and_a_peer_write_keeps_its_fresher_credential() {
  let oauth = Arc::new(CountingOAuth {
    calls: std::sync::atomic::AtomicUsize::new(0),
    delay_ms: 120,
  });
  let (mut auth, backend) =
    storage_over_backend_with(oauth.clone(), "x-peer", &expired_oauth("old-access"));
  let writer_backend = Arc::clone(&backend);
  let (wrote_tx, wrote_rx) = std::sync::mpsc::channel::<std::time::Duration>();
  std::thread::spawn(move || {
    std::thread::sleep(std::time::Duration::from_millis(40));
    let mut peer = AuthStorageData::default();
    peer.insert(
      "x-peer",
      &oauth_credential("peer-access", now_epoch_ms() + 3_600_000),
    );
    let content = serde_json::to_string_pretty(&peer.0).unwrap_or_default();
    let t0 = std::time::Instant::now();
    writer_backend
      .with_lock(&mut |current| {
        let _ = current;
        Ok(((), Some(content.clone())))
      })
      .ok();
    wrote_tx
      .send(t0.elapsed())
      .expect("the test main thread still waits for the write");
  });
  let api_key = auth.get_api_key("x-peer");
  let write_wall = wrote_rx
    .recv_timeout(std::time::Duration::from_secs(3))
    .expect("the peer's locked write completed; a token fetch must not hold the document lock");
  assert!(
    write_wall < std::time::Duration::from_millis(60),
    "the concurrent locked write waited {write_wall:?}: the fetch holds no lock"
  );
  assert_eq!(
    api_key.as_deref(),
    Some("peer-access"),
    "the peer's fresher credential wins over this attempt's own fetch"
  );
  let stored = auth.get_all().credential("x-peer").unwrap();
  let AuthCredential::Oauth { access, .. } = stored else {
    panic!("the stored credential stays OAuth");
  };
  assert_eq!(access, "peer-access");
  assert_eq!(
    oauth.calls.load(std::sync::atomic::Ordering::SeqCst),
    1,
    "exactly one fetch ran"
  );
}

struct GatedOAuth {
  calls: std::sync::atomic::AtomicUsize,
  started: std::sync::Mutex<std::sync::mpsc::Sender<()>>,
  answers: std::sync::Mutex<std::sync::mpsc::Receiver<GateAnswer>>,
}

enum GateAnswer {
  Credential,
  Panic,
}

impl OAuthIntegration for GatedOAuth {
  fn refresh(
    &self,
    _provider: &str,
    _credentials: &AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    let failed = |text: &str| OAuthRefreshError::Flow(Arc::new(std::io::Error::other(text)));
    self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    self
      .started
      .lock()
      .unwrap()
      .send(())
      .map_err(|_| failed("the test stopped listening"))?;
    let answer = self.answers.lock().unwrap().recv();
    match answer {
      Ok(GateAnswer::Credential) => Ok(CountingOAuth::fetched_credential()),
      Ok(GateAnswer::Panic) => panic!("the token endpoint client panicked"),
      Err(_) => Err(failed("the test answers no more fetches")),
    }
  }
}

fn gated_flight() -> (
  Arc<GatedOAuth>,
  Arc<dyn AuthStorageBackend>,
  std::sync::mpsc::Receiver<()>,
  std::sync::mpsc::Sender<GateAnswer>,
) {
  let (started, started_rx) = std::sync::mpsc::channel();
  let (answer_tx, answers) = std::sync::mpsc::channel();
  let oauth = Arc::new(GatedOAuth {
    calls: std::sync::atomic::AtomicUsize::new(0),
    started: std::sync::Mutex::new(started),
    answers: std::sync::Mutex::new(answers),
  });
  let (_, backend) =
    storage_over_backend_with(oauth.clone(), "x-flight", &expired_oauth("old-access"));
  (oauth, backend, started_rx, answer_tx)
}

fn resolve_on_thread(
  oauth: &Arc<GatedOAuth>,
  backend: &Arc<dyn AuthStorageBackend>,
) -> std::thread::JoinHandle<AuthApiKeyResult> {
  let oauth: Arc<dyn OAuthIntegration> = oauth.clone();
  let backend = Arc::clone(backend);
  std::thread::spawn(move || {
    AuthStorage::from_storage(backend, oauth)
      .get_api_key_with_source_token("x-flight", /*include_fallback*/ true)
  })
}

fn assert_refresh_discarded(change: impl FnOnce(&mut AuthStorage)) {
  let (oauth, backend, started, answers) = gated_flight();
  let mut peer = AuthStorage::from_storage(Arc::clone(&backend), oauth.clone());
  let leader = resolve_on_thread(&oauth, &backend);
  started.recv().unwrap();
  change(&mut peer);
  let expected = backend.read().unwrap();
  answers.send(GateAnswer::Credential).unwrap();
  drop(answers);
  let result = leader.join().unwrap();
  assert_eq!(backend.read().unwrap(), expected);
  assert!(result.api_key.is_none());
  assert!(result.source_token.is_none());
  assert!(result.refresh_error.is_some());
}

#[test]
fn an_in_flight_refresh_cannot_recreate_a_logged_out_account() {
  assert_refresh_discarded(|peer| peer.logout("x-flight").unwrap());
}

#[test]
fn an_in_flight_refresh_cannot_overwrite_a_promoted_account() {
  assert_refresh_discarded(|peer| {
    peer
      .add_account("x-flight", expired_oauth("old-access"), "other")
      .unwrap();
    peer
      .remove_account("x-flight", &AccountSelector::Place(1))
      .unwrap()
      .unwrap();
  });
}

#[test]
fn an_in_flight_refresh_cannot_overwrite_replaced_credentials() {
  assert_refresh_discarded(|peer| {
    let accounts = peer.get_all().accounts("x-flight");
    peer
      .add_account(
        "x-flight",
        expired_oauth("replacement"),
        &accounts[0].identity,
      )
      .unwrap();
  });
}

#[test]
fn a_second_refresh_joins_the_first_flight_instead_of_fetching_again() {
  let (oauth, backend, started, answers) = gated_flight();
  let leader = resolve_on_thread(&oauth, &backend);
  started.recv().expect("the leader's fetch started");
  let joiner = resolve_on_thread(&oauth, &backend);
  backend.flights().wait_for_joiners("x-flight", 1);
  answers.send(GateAnswer::Credential).unwrap();
  drop(answers);
  let keys = [leader.join().unwrap(), joiner.join().unwrap()].map(|result| result.api_key);
  assert_eq!(
    (keys, oauth.calls.load(std::sync::atomic::Ordering::SeqCst)),
    (
      [
        Some("fetched-access".to_string()),
        Some("fetched-access".to_string())
      ],
      1
    ),
    "one flight per provider: the second caller served the first's fresh credential"
  );
}

#[test]
fn a_leader_that_panics_lands_its_flight_with_a_failure() {
  let (oauth, backend, started, answers) = gated_flight();
  let leader = resolve_on_thread(&oauth, &backend);
  started.recv().expect("the leader's fetch started");
  let joiner = resolve_on_thread(&oauth, &backend);
  backend.flights().wait_for_joiners("x-flight", 1);
  answers.send(GateAnswer::Panic).unwrap();
  assert!(leader.join().is_err(), "the leader's fetch panicked");
  let served = joiner.join().unwrap();
  assert_eq!(
    (
      served.api_key,
      served.refresh_error.map(|error| error.to_string())
    ),
    (
      None,
      Some(
        "OAuth token refresh failed for \"x-flight\": the token refresh of x-flight \
                 ended without an outcome"
          .to_string()
      )
    )
  );
}

fn read_file(path: &std::path::Path) -> serde_json::Value {
  serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_single_account_file_loads_and_migrates_in_place() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  std::fs::write(
    &path,
    serde_json::json!({
        "openai": { "type": "api_key", "key": "sk-openai-123456" },
        "mcp:linear": { "type": "mcp_static_token", "bearer": "b" },
    })
    .to_string(),
  )
  .unwrap();
  let mut auth = AuthStorage::create_with_oauth(dir.path(), Arc::new(NoOAuth));
  assert_eq!(
    (auth.get_api_key("openai"), read_file(&path),),
    (
      Some("sk-openai-123456".to_owned()),
      serde_json::json!({
          "openai": { "accounts": [
              { "type": "api_key", "key": "sk-openai-123456", "identity": "key ...123456" }
          ] },
          "mcp:linear": { "type": "mcp_static_token", "bearer": "b" },
      }),
    )
  );
}

#[test]
fn logins_add_accounts_and_a_logout_removes_only_its_account() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let mut auth = AuthStorage::create_with_oauth(dir.path(), Arc::new(NoOAuth));
  let key = |key: &str| AuthCredential::ApiKey {
    key: key.to_owned(),
  };
  let labels = [
    auth.add_account("p", key("sk-aaaa-111111"), "").unwrap(),
    auth.add_account("p", key("sk-bbbb-222222"), "").unwrap(),
    auth.add_account("p", key("sk-cccc-333333"), "").unwrap(),
    auth.add_account("p", key("sk-dddd-222222"), "").unwrap(),
  ];
  let removed = [
    auth
      .remove_account("p", &AccountSelector::Place(2))
      .unwrap(),
    auth
      .remove_account("p", &AccountSelector::Identity("key ...nobody".to_owned()))
      .unwrap(),
  ];
  let after_one = read_file(&path);
  let last = [
    auth
      .remove_account("p", &AccountSelector::Identity("key ...111111".to_owned()))
      .unwrap(),
    auth
      .remove_account("p", &AccountSelector::Place(1))
      .unwrap(),
  ];
  assert_eq!(
    (labels, removed, after_one, last, read_file(&path)),
    (
      [
        "key ...111111".to_owned(),
        "key ...222222".to_owned(),
        "key ...333333".to_owned(),
        "key ...222222".to_owned(),
      ],
      [Some("key ...222222".to_owned()), None],
      serde_json::json!({ "p": { "accounts": [
                { "type": "api_key", "key": "sk-aaaa-111111", "identity": "key ...111111" },
                { "type": "api_key", "key": "sk-cccc-333333", "identity": "key ...333333" },
            ] } }),
      [
        Some("key ...111111".to_owned()),
        Some("key ...333333".to_owned())
      ],
      serde_json::json!({}),
    )
  );
}
