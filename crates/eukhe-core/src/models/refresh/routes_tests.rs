use super::*;

fn account(identity: &str) -> Account {
  Account {
    identity: identity.to_owned(),
    limited_until_ms: None,
    credential: serde_json::Map::new(),
  }
}

fn listing(account: &Account, models: &[&str]) -> (String, Vec<ListedModel>) {
  let models = models
    .iter()
    .map(|id| ListedModel {
      id: (*id).to_owned(),
      ..ListedModel::default()
    })
    .collect();
  (account.identity.clone(), models)
}

#[test]
fn a_switch_survives_refresh_and_reopen_without_recording_login_details() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let mut accounts = [
    account("alice@example.test"),
    account("key ...abc123"),
    account(""),
  ];
  {
    let routes = ModelRoutes::new(dir.path());
    routes.served("provider", "shared", &accounts[1].identity);
    routes.listed(
      "provider",
      &[
        listing(&accounts[0], &["shared", "first", "both"]),
        listing(&accounts[1], &["both"]),
        listing(&accounts[2], &["unknown"]),
      ],
    );
    routes.served("provider", "unknown", "");
  }
  let data = std::fs::read_to_string(dir.path().join(FILE))?;
  assert!(!data.contains("alice") && !data.contains("abc123"));
  let routes = ModelRoutes::new(dir.path());
  let pick = |model| routes.preferred("provider", model, &accounts);
  assert_eq!(pick("shared"), Some(&accounts[1]));
  assert_eq!(pick("both"), Some(&accounts[0]));
  assert_eq!(pick("unknown"), None);
  assert_eq!(routes.preferred("elsewhere", "shared", &accounts), None);
  accounts.swap(0, 1);
  let reordered = |model| routes.preferred("provider", model, &accounts);
  assert_eq!(reordered("first"), Some(&accounts[1]));
  assert_eq!(reordered("both"), Some(&accounts[0]));
  assert_eq!(
    routes.preferred("provider", "shared", &accounts[1..]),
    Some(&accounts[1])
  );
  assert_eq!(routes.preferred("provider", "first", &accounts[..1]), None);
  Ok(())
}

#[test]
fn live_refresh_merges_with_independent_session_switches() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let accounts = [account("one"), account("two")];
  {
    let session = ModelRoutes::new(dir.path());
    assert_eq!(session.preferred("p", "x", &accounts), None);
    ModelRoutes::new(dir.path()).listed("p", &[listing(&accounts[0], &["x"])]);
    assert_eq!(session.preferred("p", "x", &accounts), Some(&accounts[0]));
    let alias = dir.path().join("peer");
    std::fs::create_dir(&alias)?;
    let peer = ModelRoutes::new(&alias.join(".."));
    assert_eq!(peer.preferred("p", "x", &accounts), Some(&accounts[0]));
    session.served("p", "x", "two");
    peer.served("p", "y", "one");
    session.listed("p", &[listing(&accounts[1], &["z"])]);
  }
  let routes = ModelRoutes::new(dir.path());
  assert_eq!(routes.preferred("p", "x", &accounts), Some(&accounts[1]));
  assert_eq!(routes.preferred("p", "y", &accounts), Some(&accounts[0]));
  assert_eq!(routes.preferred("p", "z", &accounts), Some(&accounts[1]));
  Ok(())
}

#[test]
fn live_routes_follow_peer_replacements_and_relistings() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let alias = dir.path().join("peer");
  std::fs::create_dir(&alias)?;
  let session = ModelRoutes::new(dir.path());
  let peer = ModelRoutes::new(&alias.join(".."));
  let accounts = [account("one"), account("two")];
  let pick = |model| session.preferred("p", model, &accounts);
  assert_eq!(pick("x"), None);
  peer.listed(
    "p",
    &[listing(&accounts[0], &["x"]), listing(&accounts[1], &["y"])],
  );
  assert_eq!(pick("x"), Some(&accounts[0]));
  let path = dir.path().join(FILE);
  let modified = path.metadata()?.modified()?;
  let relisted = [listing(&accounts[0], &["y"]), listing(&accounts[1], &["x"])];
  peer.listed("p", &relisted);
  std::fs::File::open(&path)?.set_modified(modified)?;
  assert_eq!(pick("x"), Some(&accounts[1]));
  assert_eq!(pick("y"), Some(&accounts[0]));
  let inode = path.metadata()?.ino();
  peer.listed("p", &relisted);
  assert_eq!(path.metadata()?.ino(), inode);
  session.served("p", "y", "two");
  peer.served("p", "y", "one");
  session.served("p", "y", "two");
  assert_eq!(peer.preferred("p", "y", &accounts), Some(&accounts[1]));
  std::fs::remove_file(path)?;
  assert_eq!(pick("y"), None);
  Ok(())
}

#[test]
fn unavailable_storage_keeps_routes_in_memory() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let blocked = dir.path().join("not-a-directory");
  std::fs::write(&blocked, "")?;
  let session = ModelRoutes::new(&blocked);
  let accounts = [account("one"), account("two")];
  session.served("p", "x", "two");
  session.listed("p", &[listing(&accounts[0], &["y"])]);
  assert_eq!(session.preferred("p", "x", &accounts), Some(&accounts[1]));
  assert_eq!(session.preferred("p", "y", &accounts), Some(&accounts[0]));
  Ok(())
}
