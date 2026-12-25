use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::chat::Chat;
use super::view::Part;
use super::{AppendKey, Kind};

/// One message line of `main/`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MessageRecord {
  pub i: u64,
  pub kind: Kind,
  pub text: String,
  /// Bytes of `kind + ": " + text`.
  pub size: usize,
  /// ISO time the message was written (imports keep their source date).
  pub date: String,
  /// The idempotency key of a keyed append; absent on every other line.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub key: Option<AppendKey>,
}

impl MessageRecord {
  pub(crate) fn labeled_size(kind: Kind, text: &str) -> usize {
    kind.as_str().len() + ": ".len() + text.len()
  }
}

/// The newest keyed message of one append scope: a keyed append at or
/// below `seq` is already in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScopeMark {
  pub seq: u64,
  pub id: u64,
}

/// One node line of `tree/`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct NodeRecord {
  pub l: u32,
  pub i: u64,
  pub text: String,
  /// Bytes of `text`.
  pub size: usize,
}

/// One merge-batch line of `tree/`: the parts one batch of the view's
/// sawtooth merged, as `[l, i]` pairs in merge order (§3.2). A batch runs
/// at every message while the view is over its ceiling or still shrinking
/// toward its floor, and logs a line even when it merges nothing, so a
/// restart knows whether the next message goes on shrinking.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MergeRecord {
  pub merge: Vec<(u32, u64)>,
  /// The view was still over its floor after the batch: the next message
  /// merges what it can. Absent (false) on lines from before it was
  /// logged.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub open: bool,
  /// The number of messages when the batch ran. Absent on lines from
  /// before it was logged and on a saved view imported as merges.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub t: Option<u64>,
}

impl MergeRecord {
  /// The record of the merged `parts`, in order, outside any batch (a
  /// saved view imported as merges).
  pub(crate) fn of(parts: &[Part]) -> MergeRecord {
    MergeRecord {
      merge: parts.iter().map(|part| (part.l, part.i)).collect(),
      open: false,
      t: None,
    }
  }
}

/// A line of `tree/`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum TreeLine {
  Node(NodeRecord),
  Merge(MergeRecord),
}

/// Where one message lives on disk: its text is read back on demand, so
/// the process never holds the whole log in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MessageMeta {
  pub kind: Kind,
  pub size: usize,
  pub date: String,
  /// Index into [`Store::files`].
  pub file: usize,
  pub offset: u64,
  pub len: usize,
}

/// Whether a load may fix the files it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadMode {
  /// The owner's load: a file without a final newline gets one, so the
  /// next write starts on its own line.
  Repair,
  /// A reader beside a live owner (the browse page): nothing is written.
  ReadOnly,
}

/// The loaded chat: every message (by id) and every node.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
  pub messages: Vec<MessageMeta>,
  pub nodes: Vec<NodeRecord>,
  /// The view's merge batches, in log order.
  pub merges: Vec<MergeRecord>,
  /// The newest keyed message of each append scope.
  pub scopes: HashMap<String, ScopeMark>,
  /// Problems found and skipped (torn lines, foreign nodes).
  pub problems: Vec<String>,
}

/// The files of the chat directory and the two appenders.
#[derive(Debug)]
pub(crate) struct Store {
  files: Vec<PathBuf>,
  main: Appender,
  tree: Appender,
}

#[derive(Debug)]
struct Appender {
  dir: PathBuf,
  open: Option<OpenDay>,
}

#[derive(Debug)]
struct OpenDay {
  day: String,
  path: PathBuf,
  file: File,
  len: u64,
  /// The file's index in [`Store::files`] (messages only).
  index: Option<usize>,
}

impl Store {
  /// Load the chat at `root`, creating its directories when missing.
  ///
  /// # Errors
  ///
  /// Returns an error when a directory or file cannot be read, a repair
  /// write fails, or the message ids are not exactly `0..T`.
  pub(crate) fn open(root: &Path, mode: LoadMode) -> io::Result<(Store, Loaded)> {
    let main_dir = root.join("main");
    let tree_dir = root.join("tree");
    if mode == LoadMode::Repair {
      fs::create_dir_all(&main_dir)?;
      fs::create_dir_all(&tree_dir)?;
      crate::platform::restrict_dir(root)?;
    }
    let mut loaded = Loaded::default();
    let mut messages = Vec::new();
    let files = read_stream(
      &main_dir,
      mode,
      "message",
      &mut loaded.problems,
      |record: MessageRecord, file, offset, len| {
        note_scope(&mut loaded.scopes, record.key, record.i);
        messages.push((
          record.i,
          MessageMeta {
            kind: record.kind,
            size: MessageRecord::labeled_size(record.kind, &record.text),
            date: record.date,
            file,
            offset,
            len,
          },
        ));
      },
    )?;
    messages.sort_by_key(|(i, _)| *i);
    for (position, (i, _)) in messages.iter().enumerate() {
      if *i != position as u64 {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          format!(
            "the chat log at {} is not contiguous: expected message {position}, found {i}",
            main_dir.display()
          ),
        ));
      }
    }
    loaded.messages = messages.into_iter().map(|(_, meta)| meta).collect();
    read_stream(
      &tree_dir,
      mode,
      "tree",
      &mut loaded.problems,
      |record, _, _, _| match record {
        TreeLine::Node(node) => loaded.nodes.push(node),
        TreeLine::Merge(batch) => loaded.merges.push(batch),
      },
    )?;
    Ok((
      Store {
        files,
        main: Appender {
          dir: main_dir,
          open: None,
        },
        tree: Appender {
          dir: tree_dir,
          open: None,
        },
      },
      loaded,
    ))
  }

  /// Append one message (write + fsync) to the file of `day`.
  ///
  /// # Errors
  ///
  /// Returns an error when the record cannot be written and synced.
  pub(crate) fn append_message(
    &mut self,
    record: &MessageRecord,
    day: &str,
  ) -> io::Result<MessageMeta> {
    let (open, offset, len) = self.main.append(record, day)?;
    let file = *open.index.get_or_insert_with(|| {
      // A reopened day keeps the index its file got at load.
      if let Some(index) = self.files.iter().position(|known| *known == open.path) {
        return index;
      }
      self.files.push(open.path.clone());
      self.files.len() - 1
    });
    Ok(MessageMeta {
      kind: record.kind,
      size: record.size,
      date: record.date.clone(),
      file,
      offset,
      len,
    })
  }

  /// Append one node (write + fsync) to the file of `day`.
  ///
  /// # Errors
  ///
  /// Returns an error when the record cannot be written and synced.
  pub(crate) fn append_node(&mut self, record: &NodeRecord, day: &str) -> io::Result<()> {
    self.tree.append(record, day).map(|_| ())
  }

  /// Append one merge batch (write + fsync) to the tree file of `day`.
  ///
  /// # Errors
  ///
  /// Returns an error when the record cannot be written and synced.
  pub(crate) fn append_merge(&mut self, record: &MergeRecord, day: &str) -> io::Result<()> {
    self.tree.append(record, day).map(|_| ())
  }

  /// Resolve an id once. Readers use the indexed date even when they
  /// need the original text from disk.
  pub(super) fn read_indexed<'a>(
    &self,
    chat: &'a Chat,
    id: u64,
  ) -> anyhow::Result<(&'a MessageMeta, MessageRecord)> {
    let Some(meta) = chat.message(id) else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "message {id} is not indexed"
      )));
    };
    Ok((meta, self.read_message(meta)?))
  }

  /// Read one message back from its line.
  ///
  /// # Errors
  ///
  /// Returns an error when the line cannot be read or parsed.
  pub(crate) fn read_message(&self, meta: &MessageMeta) -> io::Result<MessageRecord> {
    let Some(path) = self.files.get(meta.file) else {
      return Err(::core::convert::Into::into(io::Error::new(
        io::ErrorKind::NotFound,
        "message file index out of range",
      )));
    };
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(meta.offset))?;
    let mut line = vec![0; meta.len];
    file.read_exact(&mut line)?;
    serde_json::from_slice(&line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
  }
}

/// Record that message `id` carries `key`: its scope's mark moves up to it.
pub(crate) fn note_scope(scopes: &mut HashMap<String, ScopeMark>, key: Option<AppendKey>, id: u64) {
  let Some(key) = key else {
    return;
  };
  let mark = ScopeMark { seq: key.seq, id };
  scopes
    .entry(key.scope)
    .and_modify(|current| {
      if current.seq < key.seq {
        *current = mark;
      }
    })
    .or_insert(mark);
}

impl Appender {
  /// Append and sync one JSON line. Return the open file and the byte
  /// range of the record, excluding the newline.
  fn append(
    &mut self,
    record: &impl serde::Serialize,
    day: &str,
  ) -> io::Result<(&mut OpenDay, u64, usize)> {
    let mut line = serde_json::to_vec(record).map_err(io::Error::other)?;
    line.push(b'\n');
    let reopen = self.open.as_ref().is_none_or(|open| open.day != day);
    if reopen {
      let path = self.dir.join(format!("{day}.jsonl"));
      let existed = path.exists();
      let mut options = OpenOptions::new();
      options.create(true).append(true);
      crate::platform::set_private_mode(&mut options);
      let file = options.open(&path)?;
      if !existed {
        // The new name must survive a crash too.
        crate::platform::fs::sync_directory(&self.dir)?;
      }
      let len = file.metadata()?.len();
      self.open = Some(OpenDay {
        day: day.to_string(),
        path,
        file,
        len,
        index: None,
      });
    }
    let Some(open) = self.open.as_mut() else {
      return Err(::core::convert::Into::into(io::Error::other(
        "day file is not open",
      )));
    };
    let offset = open.len;
    write_synced(&mut open.file, &line)?;
    open.len += line.len() as u64;
    Ok((open, offset, line.len() - 1))
  }
}

pub(super) fn write_synced(file: &mut File, bytes: &[u8]) -> io::Result<()> {
  file.write_all(bytes)?;
  file.sync_all()
}

/// Only a missing file or directory counts as absence.
pub(super) fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  crate::platform::fs::missing(result)
}

/// The `*.jsonl` files of a stream directory, sorted by name (day).
fn day_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
  let Some(entries) = optional(fs::read_dir(dir))? else {
    return Ok(Vec::new());
  };
  let mut files = Vec::new();
  for entry in entries {
    let path = entry?.path();
    if path
      .extension()
      .is_some_and(|extension| extension == "jsonl")
      && path.is_file()
    {
      files.push(path);
    }
  }
  files.sort();
  Ok(files)
}

/// Read a stream in day order, passing each record's file index and byte
/// range alongside it. Repair the last line before reporting any torn
/// records. Parse in place so a day's messages need no second copy.
fn read_stream<T: serde::de::DeserializeOwned>(
  dir: &Path,
  mode: LoadMode,
  stream: &str,
  problems: &mut Vec<String>,
  mut accept: impl FnMut(T, usize, u64, usize),
) -> io::Result<Vec<PathBuf>> {
  let files = day_files(dir)?;
  for (file, path) in files.iter().enumerate() {
    let bytes = fs::read(path)?;
    if mode == LoadMode::Repair && !bytes.is_empty() && !bytes.ends_with(b"\n") {
      problems.push(format!(
        "{}: the last line had no newline; one was appended",
        path.display()
      ));
      let mut writer = OpenOptions::new().append(true).open(path)?;
      write_synced(&mut writer, b"\n")?;
    }
    let mut offset = 0;
    for line in bytes.split(|byte| *byte == b'\n') {
      if !line.is_empty() {
        (serde_json::from_slice(line)).map_or_else(
          |error| {
            problems.push(format!(
              "{}: skipped a torn {stream} line at byte {offset}: {error}",
              path.display()
            ));
          },
          |record| accept(record, file, offset, line.len()),
        );
      }
      offset += line.len() as u64 + 1;
    }
  }
  Ok(files)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
