use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::once::Seen;
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_docs::{Change, Witness};
use eukhe_durable::harness::effects::EffectKind;
use eukhe_durable::harness::types::{ToolExecutionApi, ToolProbe};
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ProbedFile {
  path: PathBuf,
  base: Option<String>,
  next: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct WriteProbe {
  files: Vec<ProbedFile>,
}

fn digest(bytes: &[u8]) -> String {
  format!("{:x}", Sha256::digest(bytes))
}

pub(super) struct ProbeWitness {
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
  runtime: tokio::runtime::Handle,
  probe: Mutex<WriteProbe>,
}

impl ProbeWitness {
  pub(super) fn new(api: Arc<dyn ToolExecutionApi>, cx: &Context) -> Self {
    Self {
      api,
      cx: cx.clone(),
      runtime: tokio::runtime::Handle::current(),
      probe: Mutex::new(WriteProbe::default()),
    }
  }
}

impl Witness for ProbeWitness {
  fn changing(&self, changes: &[Change<'_>]) -> std::io::Result<()> {
    let record = {
      let mut probe = self.probe.lock().unwrap_or_else(PoisonError::into_inner);
      for change in changes {
        let file = ProbedFile {
          path: change.real.to_path_buf(),
          base: change.base.map(digest),
          next: change.next.map(digest),
        };
        match probe.files.iter_mut().find(|known| known.path == file.path) {
          Some(known) => *known = file,
          None => probe.files.push(file),
        }
      }
      to_json(&*probe).map_err(std::io::Error::other)?
    };
    self
      .runtime
      .block_on(self.api.probe(record, &self.cx))
      .map_err(std::io::Error::other)
  }
}

pub(super) fn probe() -> ToolProbe {
  ToolProbe {
    effect: EffectKind::Write,
    look: Arc::new(|record: JsonValue| {
      async move {
        tokio::task::spawn_blocking(move || seen(&record))
          .await
          .unwrap_or(Seen::Dark)
      }
      .boxed()
    }),
  }
}

fn seen(record: &JsonValue) -> Seen {
  let Ok(probe) = from_json::<WriteProbe>(record) else {
    return Seen::Dark;
  };
  if probe.files.is_empty() {
    return Seen::Dark;
  }
  let (mut landed, mut clean) = (true, true);
  for file in &probe.files {
    let now = match std::fs::read(&file.path) {
      Ok(bytes) => Some(digest(&bytes)),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
      Err(_) => return Seen::Dark,
    };
    landed &= now == file.next;
    clean &= now == file.base;
  }
  match (landed, clean) {
    (true, _) => Seen::Landed,
    (false, true) => Seen::Clean,
    (false, false) => Seen::Dark,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn record(dir: &std::path::Path, files: &[(&str, Option<&str>, Option<&str>)]) -> JsonValue {
    to_json(&WriteProbe {
      files: files
        .iter()
        .map(|(name, base, next)| ProbedFile {
          path: dir.join(name),
          base: base.map(|text| digest(text.as_bytes())),
          next: next.map(|text| digest(text.as_bytes())),
        })
        .collect(),
    })
    .unwrap()
  }

  #[test]
  fn the_files_tell_whether_a_write_landed() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();
    std::fs::write(dir.join("old.txt"), "old\n").unwrap();
    std::fs::write(dir.join("other.txt"), "other\n").unwrap();
    let cases = [
      record(dir, &[("new.txt", Some("old\n"), Some("new\n"))]),
      record(dir, &[("old.txt", Some("old\n"), Some("new\n"))]),
      record(dir, &[("other.txt", Some("old\n"), Some("new\n"))]),
      record(dir, &[("new.txt", None, Some("new\n"))]),
      record(dir, &[("absent.txt", None, Some("new\n"))]),
      record(dir, &[("absent.txt", Some("old\n"), None)]),
      record(
        dir,
        &[
          ("new.txt", Some("old\n"), Some("new\n")),
          ("old.txt", Some("old\n"), Some("new\n")),
        ],
      ),
      record(dir, &[]),
      JsonValue::from(serde_json::json!({ "files": "not a list" })),
    ];
    assert_eq!(
      cases.iter().map(seen).collect::<Vec<_>>(),
      [
        Seen::Landed,
        Seen::Clean,
        Seen::Dark,
        Seen::Landed,
        Seen::Clean,
        Seen::Landed,
        Seen::Dark,
        Seen::Dark,
        Seen::Dark,
      ]
    );
  }
}
