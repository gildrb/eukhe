use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::Path;

use super::manifest::{
  is_safe_relative_path, symlink_target_stays_inside, Baseline, CapturedEntry, ExcludedEntry,
  SnapshotManifest, BLOBS_DIR, MANIFEST_FILE, MANIFEST_VERSION,
};
use super::SnapshotError;

const COMMIT_HEX_LEN: usize = 40;
const SHA256_COMMIT_HEX_LEN: usize = 64;

const DIGEST_HEX_LEN: usize = 64;

pub(crate) const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Deletions {
  Allowed,
  Forbidden,
}

struct Layer<'a> {
  entries: &'a [CapturedEntry],
  list: &'static str,
  deletions: Deletions,
  excluded: &'a [ExcludedEntry],
  excluded_list: &'static str,
}

fn layers(manifest: &SnapshotManifest) -> impl Iterator<Item = Layer<'_>> {
  let delta = Layer {
    entries: &manifest.captured,
    list: "captured",
    deletions: Deletions::Allowed,
    excluded: &manifest.excluded,
    excluded_list: "excluded",
  };
  let baseline = match &manifest.baseline {
    Some(Baseline::HeadTree { entries, excluded }) => Some(Layer {
      entries,
      list: "baseline",
      deletions: Deletions::Forbidden,
      excluded,
      excluded_list: "baseline excluded",
    }),
    Some(Baseline::External) | None => None,
  };
  std::iter::once(delta).chain(baseline)
}

fn rejection(staging_dir: &Path) -> impl Fn(String) -> SnapshotError + '_ {
  |detail| SnapshotError::Verification {
    staging_dir: staging_dir.to_path_buf(),
    detail,
  }
}

/// # Errors
pub fn verify_workspace_snapshot(staging_dir: &Path) -> Result<SnapshotManifest, SnapshotError> {
  let manifest_path = staging_dir.join(MANIFEST_FILE);
  let manifest = read_manifest(&manifest_path)?;
  verify_structure(staging_dir, &manifest)?;
  verify_baseline_invariant(staging_dir, &manifest)?;
  verify_blobs(staging_dir, &manifest)?;
  Ok(manifest)
}

fn read_manifest(path: &Path) -> Result<SnapshotManifest, SnapshotError> {
  let reject = |detail: String| SnapshotError::Manifest {
    path: path.to_path_buf(),
    detail,
  };
  let metadata =
    std::fs::symlink_metadata(path).map_err(|error| reject(format!("unreadable: {error}")))?;
  if !metadata.is_file() {
    return Err(reject("manifest is not a regular file".to_string()));
  }
  if metadata.len() > MAX_MANIFEST_BYTES {
    return Err(reject(format!(
      "manifest is {} bytes, cap is {MAX_MANIFEST_BYTES}",
      metadata.len()
    )));
  }
  let file = std::fs::File::open(path).map_err(|error| reject(format!("unreadable: {error}")))?;
  let mut bytes = Vec::new();
  std::io::Read::take(file, MAX_MANIFEST_BYTES)
    .read_to_end(&mut bytes)
    .map_err(|error| reject(format!("unreadable: {error}")))?;
  let manifest: SnapshotManifest =
    serde_json::from_slice(&bytes).map_err(|error| reject(format!("invalid JSON: {error}")))?;
  if manifest.version != MANIFEST_VERSION {
    return Err(reject(format!(
      "unsupported version {} (expected {MANIFEST_VERSION})",
      manifest.version
    )));
  }
  Ok(manifest)
}

fn verify_structure(staging_dir: &Path, manifest: &SnapshotManifest) -> Result<(), SnapshotError> {
  let reject = rejection(staging_dir);
  if let Some(head) = &manifest.head_commit {
    if !is_lower_hex(head, COMMIT_HEX_LEN) && !is_lower_hex(head, SHA256_COMMIT_HEX_LEN) {
      return Err(reject(format!("malformed head commit {head:?}")));
    }
  }
  for layer in layers(manifest) {
    verify_layer(staging_dir, &layer)?;
  }
  verify_disjoint_paths(staging_dir, manifest)
}

fn verify_disjoint_paths(
  staging_dir: &Path,
  manifest: &SnapshotManifest,
) -> Result<(), SnapshotError> {
  let reject = rejection(staging_dir);
  let mut claimed = HashMap::new();
  let claims = layers(manifest).flat_map(|layer| {
    let captured = layer
      .entries
      .iter()
      .map(move |entry| (entry.path(), layer.list));
    let excluded = layer
      .excluded
      .iter()
      .map(move |entry| (entry.path.as_str(), layer.excluded_list));
    captured.chain(excluded)
  });
  for (path, list) in claims {
    if let Some(prior) = claimed.insert(path, list) {
      return Err(reject(format!(
        "path {path:?} is claimed by both the {prior} and {list} lists"
      )));
    }
  }
  Ok(())
}

fn verify_layer(staging_dir: &Path, layer: &Layer<'_>) -> Result<(), SnapshotError> {
  let reject = rejection(staging_dir);
  let check_path = |list: &str, previous: Option<&str>, path: &str| {
    if !is_safe_relative_path(path) {
      return Err(reject(format!("unsafe {list} path {path:?}")));
    }
    if previous.is_some_and(|prior| prior >= path) {
      return Err(reject(format!(
        "{list} entries out of order or duplicated at {path:?}"
      )));
    }
    Ok(())
  };
  let list = layer.list;
  let mut previous = None;
  for entry in layer.entries {
    let path = entry.path();
    check_path(list, previous, path)?;
    previous = Some(path);
    match entry {
      CapturedEntry::File { sha256, .. } => {
        if !is_lower_hex(sha256, DIGEST_HEX_LEN) {
          return Err(reject(format!("malformed blob digest {sha256:?}")));
        }
      }
      CapturedEntry::Symlink { target, .. } => {
        if !symlink_target_stays_inside(path, target) {
          return Err(reject(format!(
            "symlink at {path:?} in {list} escapes the worktree"
          )));
        }
      }
      CapturedEntry::Deleted { .. } => {
        if layer.deletions == Deletions::Forbidden {
          return Err(reject(format!(
            "deletion in {list} at {path:?}: baseline entries must be files or symlinks"
          )));
        }
      }
    }
  }
  let mut previous = None;
  for entry in layer.excluded {
    check_path(layer.excluded_list, previous, &entry.path)?;
    previous = Some(entry.path.as_str());
  }
  Ok(())
}

fn verify_baseline_invariant(
  staging_dir: &Path,
  manifest: &SnapshotManifest,
) -> Result<(), SnapshotError> {
  let reject = rejection(staging_dir);
  match (&manifest.head_commit, &manifest.baseline) {
    (None, None) | (Some(_), Some(Baseline::External | Baseline::HeadTree { .. })) => Ok(()),
    (None, Some(_)) => Err(reject("baseline present without a head commit".to_string())),
    (Some(head), None) => Err(reject(format!(
      "head commit {head} has no baseline in the manifest"
    ))),
  }
}

fn verify_blobs(staging_dir: &Path, manifest: &SnapshotManifest) -> Result<(), SnapshotError> {
  let reject = rejection(staging_dir);
  let blobs_dir = staging_dir.join(BLOBS_DIR);
  let mut referenced: HashSet<&str> = HashSet::new();
  let file_entries =
    layers(manifest).flat_map(|layer| layer.entries.iter().map(move |entry| (layer.list, entry)));
  for (list, entry) in file_entries {
    let CapturedEntry::File {
      path,
      sha256,
      bytes,
      ..
    } = entry
    else {
      continue;
    };
    let first_reference = referenced.insert(sha256.as_str());
    let blob = blobs_dir.join(sha256);
    let metadata = std::fs::symlink_metadata(&blob).map_err(|error| {
      reject(format!(
        "missing blob {sha256} for {list} {path:?}: {error}"
      ))
    })?;
    if !metadata.is_file() {
      return Err(reject(format!("blob {sha256} is not a regular file")));
    }
    if metadata.len() != *bytes {
      return Err(reject(format!(
        "blob {sha256} for {list} {path:?} is {} bytes, manifest says {bytes}",
        metadata.len()
      )));
    }
    if !first_reference {
      continue;
    }
    let digest = super::file_digest(&blob, 128 * 1024)
      .map_err(|error| reject(format!("unreadable blob {sha256}: {error}")))?;
    let digest = format!("{digest:x}");
    if digest != *sha256 {
      return Err(reject(format!(
        "blob {sha256} for {list} {path:?} hashes to {digest}"
      )));
    }
  }
  let staged: HashSet<String> = std::fs::read_dir(&blobs_dir)
    .map_err(|error| reject(format!("unreadable blobs directory: {error}")))?
    .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
    .collect::<Result<HashSet<_>, _>>()
    .map_err(|error| reject(format!("unreadable blobs directory: {error}")))?;
  if let Some(unreferenced) = staged
    .iter()
    .find(|name| !referenced.contains(name.as_str()))
  {
    return Err(reject(format!("unreferenced blob {unreferenced}")));
  }
  if let Some(missing) = referenced.iter().find(|name| !staged.contains(**name)) {
    return Err(reject(format!("missing blob {missing}")));
  }
  Ok(())
}

fn is_lower_hex(value: &str, len: usize) -> bool {
  value.len() == len
    && value
      .chars()
      .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
