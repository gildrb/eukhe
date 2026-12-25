use super::identity::{build_id, product_version, Digest, Source};
use super::VERSION;

fn digest(parts: &[&[u8]]) -> u64 {
  parts
    .iter()
    .fold(Digest::new(), |digest, part| digest.update(part))
    .finish()
}

#[test]
fn a_local_build_never_claims_a_release() {
  assert_eq!(
    product_version("0.10.0", None).map_err(|error| error.to_string()),
    Ok("0.10.0-dev".to_string())
  );
  assert_eq!(VERSION, concat!(env!("CARGO_PKG_VERSION"), "-dev"));
}

/// The release check runs as the compiled Bend model
/// (`laws/semver.bend` pins the rule): one answer of each kind.
#[test]
fn a_release_build_names_a_release_of_the_workspace_series() {
  let checked = ["0.10.7", "0.11.0", "0.10.07"]
    .map(|release| product_version("0.10.0", Some(release)).map_err(|error| error.to_string()));
  assert_eq!(
    checked,
    [
      Ok("0.10.7".to_string()),
      Err(
        "EUKHE_RELEASE_VERSION 0.11.0 is not of the series of the workspace version 0.10.0"
          .to_string()
      ),
      Err("EUKHE_RELEASE_VERSION \"0.10.07\" is not a version major.minor.patch".to_string()),
    ]
  );
}

// Regression: dirty builds of one commit and builds without git shared ids,
// so the stale-daemon check took another build for this one.
#[test]
fn builds_of_other_inputs_get_other_ids_and_equal_inputs_the_same() {
  let commit = "0123456789abcdef0123456789abcdef01234567";
  let ids = [
    build_id("0.10.3", &Source::Commit(commit)),
    build_id("0.10.3", &Source::Commit(commit)),
    build_id("0.10.0-dev", &Source::Commit(commit)),
    build_id(
      "0.10.0-dev",
      &Source::Changed {
        commit,
        digest: digest(&[b"diff one"]),
      },
    ),
    build_id(
      "0.10.0-dev",
      &Source::Changed {
        commit,
        digest: digest(&[b"diff two"]),
      },
    ),
    build_id(
      "0.10.0-dev",
      &Source::Files {
        digest: digest(&[b"a.rs", b"fn a() {}"]),
      },
    ),
    build_id(
      "0.10.0-dev",
      &Source::Files {
        digest: digest(&[b"a.rs", b"fn b() {}"]),
      },
    ),
  ];
  assert_eq!(
    ids,
    [
      "0.10.3+0123456789ab",
      "0.10.3+0123456789ab",
      "0.10.0-dev+0123456789ab",
      "0.10.0-dev+0123456789ab.dirty.55224e0637d0b8be",
      "0.10.0-dev+0123456789ab.dirty.8e219505c7292b64",
      "0.10.0-dev+src.c66425faecd753c8",
      "0.10.0-dev+src.b127a04b6cc1bc03",
    ]
    .map(String::from)
  );
}

#[test]
fn the_digest_separates_its_parts() {
  assert_ne!(digest(&[b"ab", b"c"]), digest(&[b"a", b"bc"]));
}
