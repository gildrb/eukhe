#[path = "src/identity.rs"]
#[allow(dead_code)] // the crate's tests use what the build script does not
mod identity;

use std::path::{Path, PathBuf};
use std::process::Command;

use identity::{build_id, product_version, Digest, Source};

const COMMIT_ENV: &str = "EUKHE_BUILD_COMMIT";
const RELEASE_ENV: &str = "EUKHE_RELEASE_VERSION";
const NIX_DIRTY_SUFFIX: &str = "-dirty";
const INPUTS: [&str; 10] = [
  "Cargo.toml",
  "Cargo.lock",
  "rust-toolchain.toml",
  "apps",
  "crates",
  "engine",
  "integrations",
  "protocol",
  "runtime",
  "verification",
];
const NOT_INPUTS: [&str; 1] = ["crates/eukhe-sdk/ts"];
const SKIPPED_DIRS: [&str; 2] = ["target", "node_modules"];

fn pathspecs() -> Vec<String> {
  INPUTS
    .iter()
    .map(|input| (*input).to_owned())
    .chain(NOT_INPUTS.iter().map(|tree| format!(":(exclude){tree}")))
    .collect()
}

fn main() {
  println!("cargo:rerun-if-env-changed={COMMIT_ENV}");
  println!("cargo:rerun-if-env-changed={RELEASE_ENV}");
  let root = std::env::current_dir()
    .expect("the build script runs in its package directory")
    .join("../..");
  let release = std::env::var(RELEASE_ENV)
    .ok()
    .filter(|value| !value.is_empty());
  let version = product_version(env!("CARGO_PKG_VERSION"), release.as_deref())
    .unwrap_or_else(|error| panic!("{error}"));
  let env_commit = std::env::var(COMMIT_ENV)
    .ok()
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty());
  let id = match origin(env_commit, &root) {
    Origin::Commit(commit) => build_id(&version, &Source::Commit(&commit)),
    Origin::Changed { commit, digest } => build_id(
      &version,
      &Source::Changed {
        commit: &commit,
        digest,
      },
    ),
    Origin::Files => build_id(
      &version,
      &Source::Files {
        digest: files_digest(&root),
      },
    ),
  };
  println!("cargo:rustc-env=EUKHE_VERSION={version}");
  println!("cargo:rustc-env=EUKHE_BUILD_ID={id}");
}

enum Origin {
  Commit(String),
  Changed { commit: String, digest: u64 },
  Files,
}

fn origin(env_commit: Option<String>, root: &Path) -> Origin {
  match env_commit {
    Some(commit) => match commit.strip_suffix(NIX_DIRTY_SUFFIX) {
      Some(rev) => Origin::Changed {
        commit: rev.to_owned(),
        digest: files_digest(root),
      },
      None => Origin::Commit(commit),
    },
    None => git_source(root).unwrap_or(Origin::Files),
  }
}

fn git_source(root: &Path) -> Option<Origin> {
  let top = PathBuf::from(git_text(root, &["rev-parse", "--show-toplevel"])?);
  let head = git_text(&top, &["rev-parse", "HEAD"])?;
  watch_git_state(&top);
  let specs = pathspecs();
  let specs = specs.iter().map(String::as_str).collect::<Vec<_>>();
  let tracked = [&["ls-files", "-z", "--"][..], &specs].concat();
  for path in nul_separated(&git_bytes(&top, &tracked)?) {
    watch(&top.join(path));
  }
  let diff = [
    &[
      "--no-optional-locks",
      "diff",
      "HEAD",
      "--binary",
      "--no-ext-diff",
      "--no-textconv",
      "--",
    ][..],
    &specs,
  ]
  .concat();
  let changes = git_bytes(&top, &diff)?;
  let others = [
    &["ls-files", "-z", "--others", "--exclude-standard", "--"][..],
    &specs,
  ]
  .concat();
  let mut untracked = nul_separated(&git_bytes(&top, &others)?);
  untracked.sort_unstable();
  if changes.is_empty() && untracked.is_empty() {
    return Some(Origin::Commit(head));
  }
  let digest = untracked
    .into_iter()
    .fold(Digest::new().update(&changes), |digest, path| {
      let file = top.join(&path);
      watch(&file);
      digest
        .update(path.as_bytes())
        .update(&std::fs::read(&file).unwrap_or_default())
    });
  Some(Origin::Changed {
    commit: head,
    digest: digest.finish(),
  })
}

fn files_digest(root: &Path) -> u64 {
  let mut files = INPUTS
    .iter()
    .flat_map(|input| collect_files(root, Path::new(input)))
    .collect::<Vec<_>>();
  files.sort_unstable();
  files
    .into_iter()
    .fold(Digest::new(), |digest, relative| {
      let file = root.join(&relative);
      watch(&file);
      digest
        .update(relative.to_string_lossy().as_bytes())
        .update(&std::fs::read(&file).unwrap_or_default())
    })
    .finish()
}

fn collect_files(root: &Path, relative: &Path) -> Vec<PathBuf> {
  let path = root.join(relative);
  if path.is_file() {
    return vec![relative.to_path_buf()];
  }
  let Ok(entries) = std::fs::read_dir(&path) else {
    return Vec::new();
  };
  entries
    .flatten()
    .flat_map(|entry| {
      let name = entry.file_name();
      let child = entry.path();
      let relative_child = relative.join(&name);
      let skipped = SKIPPED_DIRS.iter().any(|dir| name == *dir) && child.is_dir();
      let excluded = NOT_INPUTS
        .iter()
        .any(|tree| relative_child == Path::new(tree));
      if skipped || excluded {
        Vec::new()
      } else {
        collect_files(root, &relative_child)
      }
    })
    .collect()
}

fn watch_git_state(top: &Path) {
  let branch = git_text(top, &["symbolic-ref", "-q", "HEAD"]);
  let watched = ["HEAD", "index", "packed-refs"]
    .map(str::to_owned)
    .into_iter()
    .chain(branch);
  for name in watched {
    if let Some(path) = git_text(top, &["rev-parse", "--git-path", &name]) {
      watch(&top.join(path));
    }
  }
}

fn watch(path: &Path) {
  let shown = path.display().to_string();
  if path.exists() && !shown.contains('\n') {
    println!("cargo:rerun-if-changed={shown}");
  }
}

fn nul_separated(bytes: &[u8]) -> Vec<String> {
  bytes
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
    .map(|path| String::from_utf8_lossy(path).into_owned())
    .collect()
}

fn git_text(dir: &Path, args: &[&str]) -> Option<String> {
  let stdout = String::from_utf8(git_bytes(dir, args)?).ok()?;
  Some(stdout.trim().to_string())
}

fn git_bytes(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
  let output = Command::new("git")
    .arg("-C")
    .arg(dir)
    .args(args)
    .output()
    .ok()?;
  output.status.success().then_some(output.stdout)
}
