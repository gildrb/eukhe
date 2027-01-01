use std::fs::{self, File, OpenOptions};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _};
use eukhe_bend::rules::autoresearch::{Event, Lab};

use super::git::Workspace;
const EVENTS: &str = "events.jsonl";
const MAX_EVENT_BYTES: u64 = 64 << 20;

const NOTES: &str = "notes.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Durability {
  Synced,
  Buffered,
}

#[derive(Debug)]
pub(crate) struct Store {
  dir: PathBuf,
  log: Option<File>,
  seen: u64,
}

impl Store {
  pub(crate) fn dir_of(home: &Path, workspace: &Workspace) -> PathBuf {
    let root = workspace.root.to_string_lossy().replace('/', "-");
    let branch = match (&workspace.repo, workspace.branch.as_deref()) {
      (None, _) => "nogit".to_owned(),
      (Some(_), None) => "HEAD".to_owned(),
      (Some(_), Some(branch)) => branch.replace('/', "-"),
    };
    home.join(format!("{root}--{branch}"))
  }

  /// # Errors
  pub(crate) fn open(dir: PathBuf) -> anyhow::Result<(Store, Lab)> {
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let path = dir.join(EVENTS);
    let file = eukhe_platform::fs::missing(File::open(&path))
      .with_context(|| format!("could not read {}", path.display()))?;
    let mut lab = Lab::open()?;
    let mut whole = 0;
    let mut index = 0_u64;
    let mut line = Vec::new();
    if let Some(file) = file {
      let mut reader = BufReader::new(file);
      loop {
        line.clear();
        let n = reader
          .by_ref()
          .take(MAX_EVENT_BYTES + 1)
          .read_until(b'\n', &mut line)
          .with_context(|| format!("could not read {}", path.display()))?;
        if n == 0 {
          break;
        }
        index += 1;
        if !line.ends_with(b"\n") {
          loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
              break;
            }
            anyhow::ensure!(
              !chunk.contains(&b'\n'),
              "{} line {index} exceeds {MAX_EVENT_BYTES} bytes",
              path.display()
            );
            let len = chunk.len();
            reader.consume(len);
          }
          let output = OpenOptions::new()
            .write(true)
            .open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
          output.set_len(whole)?;
          output.sync_all()?;
          break;
        }
        anyhow::ensure!(
          n as u64 <= MAX_EVENT_BYTES,
          "{} line {index} exceeds {MAX_EVENT_BYTES} bytes",
          path.display()
        );
        let event: Event = serde_json::from_slice(&line)
          .with_context(|| format!("{} line {index}", path.display()))?;
        if let Err(refusal) = lab.step(&event)? {
          bail!(
            "{} line {index}: the Lab refuses the logged event: {}",
            path.display(),
            refusal.text
          );
        }
        whole += n as u64;
      }
    }
    let store = Store {
      dir,
      log: None,
      seen: whole,
    };
    Ok((store, lab))
  }

  pub(crate) fn dir(&self) -> &Path {
    &self.dir
  }

  pub(crate) fn current(&self) -> bool {
    fs::metadata(self.dir.join(EVENTS)).map_or(0, |meta| meta.len()) == self.seen
  }

  /// # Errors
  pub(crate) fn append(&mut self, event: &Event, durability: Durability) -> anyhow::Result<()> {
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    anyhow::ensure!(
      line.len() as u64 <= MAX_EVENT_BYTES,
      "autoresearch event exceeds {MAX_EVENT_BYTES} bytes"
    );
    let path = self.dir.join(EVENTS);
    let log = if let Some(log) = &mut self.log {
      log
    } else {
      self.log.insert(
        OpenOptions::new()
          .create(true)
          .append(true)
          .open(&path)
          .with_context(|| format!("could not open {}", path.display()))?,
      )
    };
    log
      .write_all(line.as_bytes())
      .with_context(|| format!("could not append to {}", path.display()))?;
    if durability == Durability::Synced {
      log
        .sync_data()
        .with_context(|| format!("could not sync {}", path.display()))?;
    }
    self.seen += line.len() as u64;
    Ok(())
  }

  /// # Errors
  pub(crate) fn run_dir(&self, run: u32) -> anyhow::Result<PathBuf> {
    let dir = self.dir.join("runs").join(format!("{run:04}"));
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    Ok(dir)
  }

  pub(crate) fn notes_path(&self) -> PathBuf {
    self.dir.join(NOTES)
  }
}
