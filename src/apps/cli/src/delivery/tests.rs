#[path = "../../tests/support/delivery.rs"]
mod fixture;

use std::fs;
use std::path::Path;

use anyhow::Result;
use fixture::{approve, checked, git, local_pair, review};
use serde_json::{json, Value};

fn request(dir: &Path, action: &Value) -> Result<()> {
  super::consume(dir, &serde_json::from_value(action.clone())?)
}

#[test]
fn publication_requires_current_independent_measurement_and_spends_before_launch() -> Result<()> {
  let home = tempfile::tempdir()?;
  let root = home.path();
  eukhe_platform::restrict_dir(root)?;
  let (commit, destination) = local_pair(root)?;
  let action = json!({"action":"push", "commit":commit, "destinations":[destination]});
  let accepted = review(&action);
  assert!(request(root, &action).is_err());
  for field in ["claimed", "checks", "lastEnd"] {
    let mut bad = accepted.clone();
    bad["acceptance"][field] = match field {
      "claimed" => json!(true),
      "checks" => json!([]),
      _ => Value::Null,
    };
    approve(root, &bad)?;
    assert!(request(root, &action).is_err());
  }
  fs::write(root.join("review.json"), serde_json::to_vec(&accepted)?)?;
  assert!(request(root, &action).is_err());
  approve(root, &accepted)?;
  let mut redirected = action.clone();
  redirected["destinations"] = json!(["other"]);
  assert!(request(root, &redirected).is_err());
  let receiver = root.join("receiver");
  assert!(!git(&receiver, &["rev-parse", "--verify", "main"])?
    .status
    .success());
  let repository = root.join("repository");
  checked(&repository, &["remote", "set-url", "origin", "wrong"])?;
  assert!(request(root, &action).is_err());
  checked(&repository, &["remote", "set-url", "origin", &destination])?;
  let results = std::thread::scope(|scope| {
    let other = scope.spawn(|| request(root, &action));
    let first = request(root, &action);
    [first, other.join().unwrap()]
  });
  assert_eq!(
    results.iter().filter(|result| result.is_ok()).count(),
    1,
    "{results:?}"
  );
  assert_eq!(checked(&receiver, &["rev-parse", "main"])?, commit);
  assert!(request(root, &action).is_err());
  Ok(())
}
