#[path = "delivery/publish.rs"]
mod publish;
#[cfg(test)]
#[path = "delivery/tests.rs"]
mod tests;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use eukhe_bend::rules::delivery::{Approval, Decision, Review};
use eukhe_core::acceptance::delivery_evidence;
use eukhe_platform::access::current_uid;
use eukhe_types::acceptance::AcceptanceState;
use eukhe_types::access::PRIVATE_DIR_MODE;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
  Push {
    commit: String,
    destinations: Vec<String>,
  },
  Release {
    commit: String,
    destinations: Vec<String>,
    repository: String,
    sha256: String,
  },
  Receive {
    before: String,
    commit: String,
    reference: String,
  },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assessment {
  transaction: Action,
  acceptance: AcceptanceState,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Grant {
  authorized: bool,
  review_sha256: String,
}

fn object_id(value: &str) -> bool {
  matches!(value.len(), 40 | 64)
    && value
      .bytes()
      .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn receive(mut input: impl BufRead) -> Result<Action> {
  let mut update = String::new();
  input.read_line(&mut update)?;
  ensure!(input.fill_buf()?.is_empty(), "expected a single ref update");
  let mut fields = update
    .strip_suffix('\n')
    .context("incomplete ref update")?
    .split(' ');
  let before = fields.next().context("missing prior object")?;
  let commit = fields.next().context("missing candidate")?;
  let reference = fields.next().context("missing ref")?;
  ensure!(
    fields.next().is_none() && reference.starts_with("refs/"),
    "invalid ref update"
  );
  ensure!(
    object_id(before) && before.len() == commit.len(),
    "invalid prior object"
  );
  Ok(Action::Receive {
    before: before.into(),
    commit: commit.into(),
    reference: reference.into(),
  })
}

fn trusted(path: &Path) -> Result<fs::Metadata> {
  let meta = fs::symlink_metadata(path)?;
  ensure!(
    meta.uid() == current_uid() && meta.mode() & 0o022 == 0,
    "untrusted staging owner or permissions"
  );
  Ok(meta)
}

fn trusted_file(path: &Path) -> Result<()> {
  let meta = trusted(path)?;
  ensure!(
    meta.is_file() && meta.nlink() == 1,
    "expected a private staging file"
  );
  Ok(())
}

fn record(state: &Path, name: &str) -> Result<Vec<u8>> {
  let path = state.join(name);
  trusted_file(&path)?;
  Ok(fs::read(path)?)
}

fn consume(state: &Path, request: &Action) -> Result<()> {
  let commit = match request {
    Action::Push { commit, .. }
    | Action::Release { commit, .. }
    | Action::Receive { commit, .. } => commit,
  };
  ensure!(
    object_id(commit) && commit.bytes().any(|b| b != b'0'),
    "expected a commit object ID"
  );
  let meta = fs::symlink_metadata(state)?;
  ensure!(
    meta.is_dir() && meta.uid() == current_uid() && meta.mode() & 0o777 == PRIVATE_DIR_MODE,
    "delivery state must be private to the publishing account"
  );
  let directory = File::open(state)?;
  directory.try_lock().context("another delivery is active")?;
  let raw = record(state, "review.json").context("independent review unavailable")?;
  let digest = format!("{:x}", Sha256::digest(&raw));
  let assessment: Assessment = serde_json::from_slice(&raw)?;
  let owner: Grant =
    serde_json::from_slice(&record(state, "approval.json").context("owner approval unavailable")?)?;
  let spent = state.join(format!("spent-{digest}"));
  let (settled, certified) = delivery_evidence(&assessment.acceptance)?;
  let approval = Approval {
    authorized: owner.authorized,
    bound: assessment.transaction == *request,
    unused: !spent.try_exists()?,
  };
  let review = Review {
    settled,
    certified,
    current: owner.review_sha256 == digest,
  };
  match Decision::try_from((approval, review))? {
    Decision::Deny => bail!("no current, certified, unused approval for this delivery"),
    Decision::Spend => {
      let plan = publish::prepare(state, &assessment.transaction)?;
      File::create_new(spent)?.sync_all()?;
      directory.sync_all()?;
      plan.execute()
    }
  }
}

fn main() -> Result<()> {
  let mut args = std::env::args_os().skip(1);
  let input = io::stdin().lock();
  match (args.next(), args.next()) {
    (Some(mode), None) if mode == "receive" => {
      consume(Path::new("hooks/eukhe-delivery"), &receive(input)?)
    }
    (Some(root), None) if Path::new(&root).is_absolute() => {
      let mut stream = UnixStream::from(input.as_fd().try_clone_to_owned()?);
      let (peer, _) = eukhe_platform::transport::std_peer_credentials(&stream)?;
      ensure!(
        peer != current_uid(),
        "worker and delivery service must use different accounts"
      );
      let request = serde_json::from_reader(BufReader::new(&stream))?;
      ensure!(
        !matches!(request, Action::Receive { .. }),
        "receive requires a Git hook"
      );
      consume(Path::new(&root), &request)?;
      stream.write_all(b"accepted\n")?;
      Ok(())
    }
    _ => bail!("usage: eukhe-delivery <absolute private directory> | receive"),
  }
}
