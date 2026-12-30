use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::signal::Peer;
use crate::GatewayConfig;

pub(crate) use eukhe_client::saved_sessions::SavedSession;

pub(crate) const LISTED_SESSIONS: usize = 9;

const TITLE_CHARS: usize = 40;

pub(crate) const ROOT_SESSION_NAME: &str = "root";

pub(crate) fn root_session(sessions: &[SavedSession]) -> Option<&SavedSession> {
  sessions
    .iter()
    .find(|saved| saved.name.as_deref() == Some(ROOT_SESSION_NAME))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SessionRef {
  pub(crate) id: String,
  pub(crate) path: String,
}

impl From<&SavedSession> for SessionRef {
  fn from(saved: &SavedSession) -> Self {
    Self {
      id: saved.id.clone(),
      path: saved.path.clone(),
    }
  }
}

pub(crate) struct Selection(PathBuf);

impl Selection {
  pub(crate) fn for_peer(config: &GatewayConfig, peer: &Peer) -> Self {
    let mut key = Sha256::new();
    key.update(config.signal.account.as_bytes());
    key.update([0, u8::from(config.root_heartbeat.is_some())]);
    key.update(config.new_session_cwd.as_os_str().as_encoded_bytes());
    key.update([0]);
    match peer {
      Peer::NoteToSelf => key.update([0]),
      Peer::Contact(address) => {
        key.update([1]);
        key.update(address.as_bytes());
      }
    }
    Self(
      config
        .session_dir
        .join(format!(".signal-{:x}.json", key.finalize())),
    )
  }

  pub(crate) async fn load(&self) -> anyhow::Result<Option<SessionRef>> {
    match tokio::fs::read(&self.0).await {
      Ok(data) => serde_json::from_slice(&data)
        .map(Some)
        .context("read the saved Signal session selection"),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
      Err(error) => Err(error).context("open the saved Signal session selection"),
    }
  }

  pub(crate) async fn save(self, session: &SessionRef) -> anyhow::Result<()> {
    let data = serde_json::to_vec(session)?;
    tokio::task::spawn_blocking(move || {
      let temporary = self.0.with_extension(uuid::Uuid::new_v4().to_string());
      let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
      let written = file
        .write_all(&data)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&temporary, &self.0));
      if written.is_err() {
        let _ = std::fs::remove_file(temporary);
      }
      written
    })
    .await?
    .context("save the Signal session selection")
  }
}

pub(crate) fn short_title(title: &str) -> String {
  let flat = title.split_whitespace().collect::<Vec<_>>().join(" ");
  if flat.chars().count() > TITLE_CHARS {
    let cut: String = flat.chars().take(TITLE_CHARS - 1).collect();
    format!("{cut}…")
  } else {
    flat
  }
}

pub(crate) fn session_line(
  number: usize,
  saved: &SavedSession,
  bound: Option<&SessionRef>,
  now_ms: u64,
) -> String {
  let marker = if bound.is_some_and(|bound| bound.id == saved.id) {
    "*"
  } else {
    ""
  };
  let title = saved
    .title
    .as_deref()
    .map_or_else(|| "(no title)".to_string(), short_title);
  let dir = std::path::Path::new(&saved.cwd).file_name().map_or_else(
    || saved.cwd.clone(),
    |name| name.to_string_lossy().into_owned(),
  );
  let age = if let Some(modified_ms) = unix_ms(&saved.modified) {
    let minutes = now_ms.saturating_sub(modified_ms) / 60_000;
    if minutes < 60 {
      format!("{minutes}m")
    } else if minutes < 24 * 60 {
      format!("{}h", minutes / 60)
    } else {
      format!("{}d", minutes / (24 * 60))
    }
  } else {
    tracing::warn!(modified = %saved.modified, path = %saved.path, "undatable session");
    "age unknown".to_string()
  };
  format!("{marker}{number}. {title} | {dir} | {age}")
}

fn unix_ms(iso: &str) -> Option<u64> {
  let timestamp = iso.strip_suffix('Z')?;
  if timestamp.as_bytes().get(10) != Some(&b'T') {
    return None;
  }
  let stamp = eukhe_types::calendar::UtcPrefix::<u32>::parse(timestamp)?;
  let [hour, minute, second] = stamp.clock;
  let millis = match stamp.suffix {
    "" => 0,
    fraction => {
      let digits = fraction.strip_prefix('.')?;
      let padded = format!("{digits:0<3}");
      padded.get(..3)?.parse::<u64>().ok()?
    }
  };
  if !(1..=12).contains(&stamp.month) || !(1..=31).contains(&stamp.day) || hour > 23 {
    return None;
  }
  if minute > 59 || second > 60 {
    return None;
  }
  let days = eukhe_types::calendar::days_from_civil(
    stamp.year,
    i64::from(stamp.month),
    i64::from(stamp.day),
  );
  let seconds = u64::try_from(days).ok()? * 86_400 + u64::from((hour * 60 + minute) * 60 + second);
  Some(seconds * 1000 + millis)
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
