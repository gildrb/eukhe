use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use eukhe_bend::rules::once::Seen;
use eukhe_bend::rules::owner::{self, Kind};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::harness::effects::EffectKind;
use eukhe_durable::harness::types::ToolProbe;
use eukhe_durable::session::{SessionError, SessionResult};
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use crate::storage::workspace_snapshot::git::git_command;

const PUSH_FLAGS: [&str; 10] = [
  "-u",
  "--set-upstream",
  "-q",
  "--quiet",
  "-v",
  "--verbose",
  "--no-verify",
  "-f",
  "--force",
  "--force-with-lease",
];

const MESSAGE_ELSEWHERE: [&str; 8] = [
  "-F",
  "--file",
  "-C",
  "--reuse-message",
  "-c",
  "--reedit-message",
  "--fixup",
  "--squash",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum GitCommand {
  Push {
    remote: Option<String>,
    refspec: Option<Refspec>,
  },
  Commit {
    message: Option<String>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Refspec {
  src: String,
  dst: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "git", rename_all = "camelCase")]
enum GitStep {
  Push {
    repo: PathBuf,
    remote: String,
    branch: String,
    sha: String,
  },
  Commit {
    repo: PathBuf,
    head: Option<String>,
    message: Option<String>,
  },
}

impl GitCommand {
  fn of(words: &[String]) -> Option<Self> {
    let [git, sub, rest @ ..] = words else {
      return None;
    };
    match (git.as_str(), sub.as_str()) {
      ("git", "push") => push(rest),
      ("git", "commit") => Some(Self::Commit {
        message: message(rest),
      }),
      _ => None,
    }
  }
}

fn push(rest: &[String]) -> Option<GitCommand> {
  let (flags, operands): (Vec<&str>, Vec<&str>) = rest
    .iter()
    .map(String::as_str)
    .partition(|word| word.starts_with('-'));
  if !flags
    .iter()
    .all(|flag| PUSH_FLAGS.contains(flag) || flag.starts_with("--force-with-lease="))
  {
    return None;
  }
  let refspec = match operands.as_slice() {
    [] | [_] => None,
    [_, spec] => Some(refspec(spec)?),
    _ => return None,
  };
  Some(GitCommand::Push {
    remote: operands.first().copied().map(str::to_owned),
    refspec,
  })
}

fn refspec(spec: &str) -> Option<Refspec> {
  let spec = spec.strip_prefix('+').unwrap_or(spec);
  let (src, dst) = spec
    .split_once(':')
    .map_or((spec, None), |(src, dst)| (src, Some(dst)));
  if src.is_empty() || dst.is_some_and(str::is_empty) {
    return None;
  }
  Some(Refspec {
    src: src.to_owned(),
    dst: dst.map(str::to_owned),
  })
}

fn message(rest: &[String]) -> Option<String> {
  let mut paragraphs = Vec::new();
  let mut words = rest.iter();
  while let Some(word) = words.next() {
    let elsewhere = MESSAGE_ELSEWHERE
      .iter()
      .any(|option| word == option || word.starts_with(&format!("{option}=")));
    if elsewhere {
      return None;
    }
    if let Some(text) = word.strip_prefix("--message=") {
      paragraphs.push(text.to_owned());
    } else if word == "--message" {
      paragraphs.push(words.next()?.clone());
    } else if let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.starts_with('-')) {
      if let Some((before, attached)) = cluster.split_once('m') {
        if before.contains(['F', 'C', 'c', 't', 'S', 'u']) {
          return None;
        }
        let text = (!attached.is_empty())
          .then(|| attached.to_owned())
          .or_else(|| words.next().cloned())?;
        paragraphs.push(text);
      }
    }
  }
  (!paragraphs.is_empty()).then(|| paragraphs.join("\n\n"))
}

/// # Errors
pub(super) async fn record(script: &str, cwd: &Path) -> SessionResult<Option<JsonValue>> {
  let Some(command) = eukhe_shell::literal_command(script)
    .as_deref()
    .and_then(GitCommand::of)
  else {
    return Ok(None);
  };
  if let Some(step) = step(cwd, command).await {
    to_json(&step).map(Some).map_err(SessionError::other)
  } else {
    Ok(None)
  }
}

async fn step(cwd: &Path, command: GitCommand) -> Option<GitStep> {
  let repo = PathBuf::from(git(cwd, &["rev-parse", "--show-toplevel"]).await?);
  match command {
    GitCommand::Commit { message } => Some(GitStep::Commit {
      head: git(&repo, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).await,
      repo,
      message,
    }),
    GitCommand::Push { remote, refspec } => {
      let current = git(&repo, &["symbolic-ref", "--short", "-q", "HEAD"]).await;
      let remote = if let Some(remote) = remote {
        remote
      } else {
        git(
          &repo,
          &["config", &format!("branch.{}.remote", current.as_deref()?)],
        )
        .await
        .unwrap_or_else(|| "origin".to_owned())
      };
      git(&repo, &["config", &format!("remote.{remote}.url")]).await?;
      let (src, branch) = match refspec {
        Some(Refspec {
          src,
          dst: Some(dst),
        }) => {
          let branch = branch_name(&dst)?.to_owned();
          (src, branch)
        }
        Some(Refspec { src, dst: None }) => {
          let full = git(&repo, &["rev-parse", "--symbolic-full-name", &src]).await?;
          let branch = full.strip_prefix("refs/heads/")?.to_owned();
          (src, branch)
        }
        None => {
          let current = current?;
          let branch = default_destination(&repo, &remote, &current).await?;
          (format!("refs/heads/{current}"), branch)
        }
      };
      let sha = git(
        &repo,
        &["rev-parse", "--verify", "-q", &format!("{src}^{{commit}}")],
      )
      .await?;
      Some(GitStep::Push {
        repo,
        remote,
        branch,
        sha,
      })
    }
  }
}

fn branch_name(dst: &str) -> Option<&str> {
  dst
    .strip_prefix("refs/heads/")
    .or_else(|| (!dst.starts_with("refs/") && dst != "HEAD").then_some(dst))
}

async fn default_destination(repo: &Path, remote: &str, current: &str) -> Option<String> {
  let mode = git(repo, &["config", "push.default"])
    .await
    .unwrap_or_else(|| "simple".to_owned());
  let tracked = git(repo, &["config", &format!("branch.{current}.remote")]).await;
  let upstream = if tracked.as_deref() == Some(remote) {
    git(repo, &["config", &format!("branch.{current}.merge")])
      .await
      .and_then(|merge| merge.strip_prefix("refs/heads/").map(str::to_owned))
  } else {
    None
  };
  match (mode.as_str(), upstream) {
    ("current", _) | ("simple", None) => Some(current.to_owned()),
    ("simple", Some(upstream)) => (upstream == current).then_some(upstream),
    ("upstream" | "tracking", upstream) => upstream,
    _ => None,
  }
}

async fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
  let output = git_command(args, dir)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .await
    .ok()?;
  if !output.status.success() {
    return None;
  }
  String::from_utf8(output.stdout).ok()
}

async fn git(dir: &Path, args: &[&str]) -> Option<String> {
  let line = git_output(dir, args).await?;
  let line = line.trim_end_matches('\n');
  (!line.is_empty()).then(|| line.to_owned())
}

pub(super) fn probe() -> ToolProbe {
  ToolProbe {
    effect: EffectKind::Tool,
    look: Arc::new(|record: JsonValue| seen(record).boxed()),
  }
}

async fn seen(record: JsonValue) -> Seen {
  let Ok(step) = from_json::<GitStep>(&record) else {
    return Seen::Dark;
  };
  let landed = match step {
    GitStep::Push {
      repo,
      remote,
      branch,
      sha,
    } => {
      let tracking = format!("refs/remotes/{remote}/{branch}");
      git(&repo, &["rev-parse", "--verify", "-q", &tracking]).await == Some(sha)
    }
    GitStep::Commit {
      repo,
      head,
      message,
    } => {
      let current = git(&repo, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).await;
      let changed = current.is_some() && current != head;
      let made = git_output(&repo, &["log", "-1", "--format=%B", "HEAD"]).await;
      changed
        && made
          .is_some_and(|made| message.is_none_or(|message| cleaned(&message) == cleaned(&made)))
    }
  };
  owner::probe(Kind::Git, landed, false).unwrap_or(Seen::Dark)
}

fn cleaned(message: &str) -> String {
  let mut lines: Vec<&str> = Vec::new();
  for line in message.lines().map(str::trim_end) {
    if line.is_empty() && lines.last().is_none_or(|last| last.is_empty()) {
      continue;
    }
    lines.push(line);
  }
  while lines.last().is_some_and(|last| last.is_empty()) {
    lines.pop();
  }
  lines.join("\n")
}

#[cfg(test)]
#[path = "git_evidence_tests.rs"]
mod tests;
