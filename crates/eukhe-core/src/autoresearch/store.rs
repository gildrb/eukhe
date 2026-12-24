use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _};
use eukhe_bend::rules::autoresearch::{Event, Lab};

use super::git::Workspace;
const EVENTS: &str = "events.jsonl";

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
    let text = match fs::read(&path) {
      Ok(bytes) => bytes,
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
      Err(error) => {
        return Err(error).with_context(|| format!("could not read {}", path.display()))
      }
    };
    let whole = text
      .iter()
      .rposition(|byte| *byte == b'\n')
      .map_or(0, |end| end + 1);
    let mut lab = Lab::open()?;
    let body = std::str::from_utf8(&text[..whole])
      .with_context(|| format!("{} is not UTF-8", path.display()))?;
    for (index, line) in body.lines().enumerate() {
      let event: Event = serde_json::from_str(line)
        .with_context(|| format!("{} line {}", path.display(), index + 1))?;
      if let Err(refusal) = lab.step(&event)? {
        bail!(
          "{} line {}: the Lab refuses the logged event: {}",
          path.display(),
          index + 1,
          refusal.text
        );
      }
    }
    if whole < text.len() {
      let file = OpenOptions::new()
        .write(true)
        .open(&path)
        .with_context(|| format!("could not open {}", path.display()))?;
      file.set_len(whole as u64)?;
      file.sync_all()?;
    }
    let store = Store {
      dir,
      log: None,
      seen: whole as u64,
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
    let path = self.dir.join(EVENTS);
    let log = match &mut self.log {
      Some(log) => log,
      None => self.log.insert(
        OpenOptions::new()
          .create(true)
          .append(true)
          .open(&path)
          .with_context(|| format!("could not open {}", path.display()))?,
      ),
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
