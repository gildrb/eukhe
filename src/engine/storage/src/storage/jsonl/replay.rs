use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};
use indexmap::IndexMap;

use super::{
  byte_size, corruption, decode_line, error_from_file, failed, is_base_content, is_current_only,
  is_reclaim_file_name, is_sidecar_file_name, number, object, parse_main_marker,
  parse_sidecar_record, type_of, Cause, Check, HistoryCommit, JsonlCorruptionError, JsonlPlanError,
  JsonlStorage, MainMarker, MainOperation, Sidecar, SidecarRecord, Staged, MAIN_FILE, REMOVE_FILE,
};
use crate::env::{
  BinaryReader, FileError, FileErrorCode, FileKind, FileSystem, OpenBinaryReaderOptions,
};
use crate::errors::StorageError;
use crate::storage::jsonl::plan::{self, Tail};
use crate::storage::MemoryStorage;
use crate::types::{ConversationId, ConversationParent, EntryId, EntryRecord, Seq, StorageWrite};

const CHUNK: usize = 64 * 1024;
const ACTIVE_SIDECARS: usize = 8;
const MAX_RECORD: usize = 64 * 1024 * 1024;
const MAX_COMMIT: usize = 128 * 1024 * 1024;

pub(super) fn check_encoded(seq: i64, size: usize) -> Result<(), StorageError> {
  if size > MAX_RECORD + 1 {
    return Err(StorageError::request(format!("JSONL commit {seq} exceeds the {MAX_RECORD}-byte record limit; split the write before retrying")));
  }
  Ok(())
}

fn check_record(name: &str, line: usize, bytes: usize) -> Result<(), StorageError> {
  if bytes > MAX_RECORD {
    return Err(StorageError::request(format!("{name} line {line} exceeds the {MAX_RECORD}-byte JSONL record limit; split the write before retrying")));
  }
  Ok(())
}

pub(super) fn check_commit(seq: i64, bytes: usize) -> Result<(), StorageError> {
  if bytes > MAX_COMMIT {
    return Err(StorageError::request(format!("JSONL commit {seq} exceeds the {MAX_COMMIT}-byte transaction limit; split the batch before retrying")));
  }
  Ok(())
}

fn read_error(name: &str, error: FileError) -> StorageError {
  failed(error_from_file(format!("read of {name}"), error))
}

fn check_cancelled(cx: &Context, name: &str) -> Result<(), StorageError> {
  if cx.aborted() {
    return Err(read_error(
      name,
      FileError::new(FileErrorCode::Aborted, "aborted", None),
    ));
  }
  Ok(())
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Line {
  offset: usize,
  number: usize,
}

#[derive(Default)]
struct Buffer {
  start: usize,
  bytes: Vec<u8>,
}

struct Log {
  reader: Box<dyn BinaryReader>,
  size: usize,
  complete: usize,
}

impl Log {
  async fn open(
    fs: &dyn FileSystem,
    path: &str,
    name: &str,
    optional: bool,
    cx: &Context,
  ) -> Result<Option<Self>, StorageError> {
    let reader = match fs
      .open_binary_reader(path, OpenBinaryReaderOptions::default(), cx)
      .await
    {
      Ok(reader) => reader,
      Err(error) if optional && error.code == FileErrorCode::NotFound => return Ok(None),
      Err(error) => return Err(read_error(name, error)),
    };
    let size = reader
      .info(cx)
      .await
      .map_err(|error| read_error(name, error))?
      .size;
    let size = usize::try_from(size).map_err(failed)?;
    let mut end = size;
    let mut last = None;
    while end != 0 {
      let start = end.saturating_sub(CHUNK);
      let bytes = read_range(&*reader, name, start..end, cx).await?;
      if let Some(newline) = memchr::memrchr(b'\n', &bytes) {
        last = Some(start + newline);
        break;
      }
      end = start;
    }
    let complete = match plan::tail(size, last).map_err(failed)? {
      Tail::Whole => size,
      Tail::Torn(size) => size,
      Tail::Odd => {
        return Err(failed(JsonlPlanError(format!(
          "the open of {name} refused its length and last newline"
        ))))
      }
    };
    if complete != last.map_or(0, |at| at + 1) || complete > size {
      return Err(failed(JsonlPlanError(format!(
        "the open of {name} cut it outside a complete record"
      ))));
    }
    Ok(Some(Self {
      reader,
      size,
      complete,
    }))
  }

  async fn next<T>(
    &self,
    name: &str,
    cursor: &mut Line,
    buffer: &mut Buffer,
    cx: &Context,
    parse: impl FnOnce(&str, usize) -> Result<T, StorageError>,
  ) -> Result<Option<T>, StorageError> {
    check_cancelled(cx, name)?;
    if cursor.offset == self.complete {
      return Ok(None);
    }
    let mut partial = Vec::new();
    let mut offset = cursor.offset;
    let line = cursor.number + 1;
    loop {
      if offset >= self.complete {
        return Err(corruption(format!(
          "Incomplete {name} line {line} during recovery"
        )));
      }
      if !(buffer.start..buffer.start + buffer.bytes.len()).contains(&offset) {
        buffer.start = offset;
        let end = self.complete.min(offset.saturating_add(CHUNK));
        buffer.bytes = read_range(&*self.reader, name, offset..end, cx).await?;
      }
      let bytes = &buffer.bytes[offset - buffer.start..];
      let end = memchr::memchr(b'\n', bytes);
      let count = end.unwrap_or(bytes.len());
      check_record(name, line, partial.len() + count)?;
      offset += count;
      if end.is_none() {
        partial.extend_from_slice(bytes);
        continue;
      }
      let data = if partial.is_empty() {
        &bytes[..count]
      } else {
        partial.extend_from_slice(&bytes[..count]);
        &partial[..]
      };
      let text = decode_line(data).map_err(|error| {
        failed(JsonlCorruptionError::caused(
          format!("Invalid UTF-8 in complete {name} line {line}"),
          Arc::new(error),
        ))
      })?;
      let parsed = parse(text, line)?;
      *cursor = Line {
        offset: offset + 1,
        number: line,
      };
      return Ok(Some(parsed));
    }
  }
}

async fn read_range(
  reader: &dyn BinaryReader,
  name: &str,
  range: Range<usize>,
  cx: &Context,
) -> Result<Vec<u8>, StorageError> {
  let bytes = reader
    .read(byte_size(range.start), byte_size(range.len()), cx)
    .await
    .map_err(|error| read_error(name, error))?;
  if bytes.len() != range.len() {
    return Err(read_error(
      name,
      FileError::new(
        FileErrorCode::Invalid,
        "file size changed during recovery",
        None,
      ),
    ));
  }
  Ok(bytes)
}

type Key = (i64, i64);

#[derive(Default)]
struct SideFile {
  name: String,
  path: String,
  cursor: Line,
  last: Option<Key>,
  ahead: Option<Key>,
  unconfirmed: Option<usize>,
  base: Option<(Key, Line)>,
  repair: Option<usize>,
  reclaim: Option<Range<usize>>,
}

struct Active {
  log: Option<Log>,
  buffer: Buffer,
}

impl SideFile {
  async fn next(
    &mut self,
    active: &mut Active,
    cx: &Context,
  ) -> Result<Option<SidecarRecord>, StorageError> {
    let Some(log) = &active.log else {
      return Ok(None);
    };
    let Some(record) = log
      .next(
        &self.name,
        &mut self.cursor,
        &mut active.buffer,
        cx,
        |text, line| parse_sidecar_record(text, &self.name, line),
      )
      .await?
    else {
      return Ok(None);
    };
    if self.last.is_some_and(|last| last >= record.position()) {
      return Err(corruption(format!(
        "Sidecar records are out of order in {}",
        self.name
      )));
    }
    Ok(Some(record))
  }

  async fn confirm(
    &mut self,
    active: &mut Active,
    key: Key,
    sidecar: Sidecar,
    cx: &Context,
  ) -> Result<Option<(JsonValue, usize)>, StorageError> {
    if self.ahead.is_some_and(|ahead| ahead > key) {
      return Ok(None);
    }
    if self.last == Some(key) {
      return Err(corruption("Sidecar record is confirmed more than once"));
    }
    loop {
      let start = self.cursor;
      let Some(record) = self.next(active, cx).await? else {
        return Ok(None);
      };
      if record.position() > key {
        self.ahead = Some(record.position());
        self.cursor = start;
        return Ok(None);
      }
      self.last = Some(record.position());
      self.ahead = None;
      if record.position() < key {
        self.unconfirmed.get_or_insert(start.offset);
        continue;
      }
      if self.unconfirmed.is_some() {
        return Err(corruption(format!(
          "Confirmed record follows an unconfirmed tail in {}",
          self.name
        )));
      }
      if record.sidecar != sidecar {
        let kind = match sidecar {
          Sidecar::Task(_) => "task",
          Sidecar::Document(_) => "document",
        };
        return Err(corruption(format!(
          "Confirmed {kind} sidecar data does not match commit {}",
          key.0
        )));
      }
      if is_base_content(&record.value) {
        self.base = Some((key, start));
      }
      return Ok(Some((record.value, self.cursor.offset - start.offset)));
    }
  }

  async fn finish(
    &mut self,
    active: &mut Active,
    summary: &Summary,
    cx: &Context,
  ) -> Result<(), StorageError> {
    let confirmed = self.unconfirmed.unwrap_or(self.cursor.offset);
    while let Some(record) = self.next(active, cx).await? {
      self.last = Some(record.position());
    }
    if active.log.as_ref().is_some_and(|log| confirmed < log.size) {
      self.repair = Some(confirmed);
    }
    self.cursor = Line::default();
    self.last = None;
    self.ahead = None;
    self.unconfirmed = None;
    match Sidecar::from_file(&self.name) {
      Some(Sidecar::Task(id)) if summary.tasks.get(&id) == Some(&false) => {
        self.reclaim = Some(0..0);
      }
      Some(Sidecar::Document(id)) if summary.current.contains(&id) => {
        if summary.retired.contains(&id) {
          self.reclaim = Some(0..0);
        } else if let Some((_, start)) = self.base {
          self.cursor = start;
          if start.offset > 0 {
            self.reclaim = Some(start.offset..confirmed);
          }
        }
      }
      _ => {}
    }
    Ok(())
  }
}

#[derive(Default)]
struct Sidecars {
  files: Vec<SideFile>,
  by_id: HashMap<Sidecar, usize>,
  active: IndexMap<usize, Active>,
  scratch: Vec<String>,
}

impl Sidecars {
  async fn list(fs: &dyn FileSystem, directory: &str, cx: &Context) -> Result<Self, StorageError> {
    let err = |error| failed(error_from_file("directory listing", error));
    let reader = fs.open_dir_reader(directory, cx).await.map_err(err)?;
    let mut sidecars = Self::default();
    loop {
      let page = reader.next(256.0, cx).await.map_err(err)?;
      for info in page.entries {
        if info.kind != FileKind::File {
          continue;
        }
        if is_sidecar_file_name(&info.name) {
          sidecars.files.push(SideFile {
            name: info.name,
            path: info.path,
            ..SideFile::default()
          });
        } else if is_reclaim_file_name(&info.name) {
          sidecars.scratch.push(info.path);
        }
      }
      if page.done {
        break;
      }
    }
    reader.close(cx).await;
    sidecars.files.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    for (index, file) in sidecars.files.iter().enumerate() {
      if let Some(id) = Sidecar::from_file(&file.name) {
        sidecars.by_id.insert(id, index);
      }
    }
    Ok(sidecars)
  }

  async fn activate(
    &mut self,
    index: usize,
    fs: &dyn FileSystem,
    cx: &Context,
  ) -> Result<(&mut SideFile, &mut Active), StorageError> {
    let file = &mut self.files[index];
    if let Some(position) = self.active.get_index_of(&index) {
      self.active.move_index(position, self.active.len() - 1);
    } else {
      if self.active.len() == ACTIVE_SIDECARS {
        if let Some((_, Active { log: Some(log), .. })) = self.active.shift_remove_index(0) {
          log.reader.close(cx).await;
        }
      }
      let log = Log::open(fs, &file.path, &file.name, true, cx).await?;
      self.active.insert(
        index,
        Active {
          log,
          buffer: Buffer::default(),
        },
      );
    }
    Ok((file, &mut self.active[&index]))
  }

  async fn finish(
    &mut self,
    fs: &dyn FileSystem,
    summary: &Summary,
    cx: &Context,
  ) -> Result<(), StorageError> {
    for index in 0..self.files.len() {
      let (file, active) = self.activate(index, fs, cx).await?;
      file.finish(active, summary, cx).await?;
    }
    Ok(())
  }

  async fn resolve(
    &mut self,
    fs: &dyn FileSystem,
    marker: &MainMarker,
    summary: Option<&Summary>,
    mut bytes: usize,
    cx: &Context,
  ) -> Result<Vec<Resolved>, StorageError> {
    let mut requests = Vec::new();
    for (index, operation) in marker.writes.iter().enumerate() {
      let (id, ordinal) = match operation {
        MainOperation::TaskSidecar { id, ordinal } => (Sidecar::Task(*id), *ordinal),
        MainOperation::Document { id, ordinal, .. } => (Sidecar::Document(*id), *ordinal),
        _ => continue,
      };
      requests.push(Resolved {
        index,
        id,
        ordinal,
        value: None,
      });
    }
    requests.sort_unstable_by_key(|request| request.ordinal);
    for request in &mut requests {
      let key = (marker.seq, request.ordinal);
      let file = self.by_id.get(&request.id).copied();
      if let Some(summary) = summary {
        let reclaimed = match request.id {
          Sidecar::Task(id) => summary.tasks.get(&id) == Some(&false),
          Sidecar::Document(id) => {
            summary.current.contains(&id)
              && (summary.retired.contains(&id)
                || file
                  .and_then(|index| self.files[index].base)
                  .is_some_and(|(base, _)| key < base))
          }
        };
        if reclaimed {
          continue;
        }
      }
      let record = if let Some(index) = file {
        let (file, active) = self.activate(index, fs, cx).await?;
        file.confirm(active, key, request.id, cx).await?
      } else {
        None
      };
      if let Some((value, size)) = record {
        if matches!(
          marker.writes[request.index],
          MainOperation::Document {
            record: Some(_),
            ..
          }
        ) && !is_base_content(&value)
        {
          return Err(corruption(format!(
            "Document creation lacks a confirmed base in commit {}",
            marker.seq
          )));
        }
        if summary.is_some() {
          bytes = bytes.saturating_add(size);
          check_commit(marker.seq, bytes)?;
          request.value = Some(value);
        }
      } else if summary.is_some() {
        return Err(corruption(format!(
          "Missing confirmed sidecar record {} at sequence {}",
          request.id.file_name(),
          marker.seq
        )));
      }
    }
    requests.sort_unstable_by_key(|request| std::cmp::Reverse(request.index));
    Ok(requests)
  }
}

struct Resolved {
  index: usize,
  id: Sidecar,
  ordinal: i64,
  value: Option<JsonValue>,
}

#[derive(Default)]
struct Summary {
  current: HashSet<i64>,
  retired: HashSet<i64>,
  tasks: HashMap<i64, bool>,
  seq: Option<i64>,
}

impl Summary {
  fn observe(&mut self, marker: &MainMarker) -> Result<(), StorageError> {
    if self.seq.is_some_and(|seq| marker.seq <= seq) {
      return Err(corruption(format!(
        "Commit sequence does not strictly increase in {MAIN_FILE}"
      )));
    }
    self.seq = Some(marker.seq);
    for write in &marker.writes {
      match write {
        MainOperation::Document {
          id,
          record: Some(record),
          ..
        } if is_current_only(record) => {
          self.current.insert(*id);
        }
        MainOperation::DocumentRetire { id, .. } => {
          self.retired.insert(*id);
        }
        MainOperation::Task { id, .. } => {
          self.tasks.insert(*id, false);
        }
        MainOperation::TaskSidecar { id, .. } => {
          self.tasks.insert(*id, true);
        }
        _ => {}
      }
    }
    Ok(())
  }
}

fn decode_write(operation: MainOperation, resolved: &mut Vec<Resolved>) -> Option<JsonValue> {
  let mut sidecar = || resolved.pop().and_then(|record| record.value);
  Some(match operation {
    MainOperation::Record(write)
    | MainOperation::Task { write, .. }
    | MainOperation::DocumentRetire { write, .. } => write,
    MainOperation::TaskSidecar { .. } => object([("type", "task".into()), ("value", sidecar()?)]),
    MainOperation::Document {
      record: Some(record),
      ..
    } => {
      let content = sidecar().unwrap_or_else(|| {
        object([
          ("kind", "base".into()),
          ("version", number(1)),
          ("value", JsonValue::object()),
        ])
      });
      object([
        ("type", "document.create".into()),
        ("record", record),
        ("content", content),
      ])
    }
    MainOperation::Document {
      id, record: None, ..
    } => object([
      ("type", "document.change".into()),
      ("id", number(id)),
      ("content", sidecar()?),
    ]),
  })
}

pub(in crate::storage::jsonl) enum Target<'a, 'b> {
  Writable(&'a JsonlStorage, Option<Check<'b>>),
  Snapshot { entries: bool },
}

impl JsonlStorage {
  pub(in crate::storage::jsonl) async fn recover(
    fs: &dyn FileSystem,
    directory: &str,
    main_path: &str,
    memory: &MemoryStorage,
    target: Target<'_, '_>,
    cx: &Context,
  ) -> Result<Option<SnapshotEntries>, StorageError> {
    let writable = matches!(target, Target::Writable(..));
    let main = Log::open(fs, main_path, MAIN_FILE, writable, cx).await?;
    let mut sides = Sidecars::list(fs, directory, cx).await?;
    let mut summary = Summary::default();
    let mut buffer = Buffer::default();
    if let Some(log) = &main {
      let mut cursor = Line::default();
      while let Some(marker) = log
        .next(MAIN_FILE, &mut cursor, &mut buffer, cx, parse_main_marker)
        .await?
      {
        summary.observe(&marker)?;
        sides.resolve(fs, &marker, None, 0, cx).await?;
      }
    }
    sides.finish(fs, &summary, cx).await?;
    let mut index = matches!(target, Target::Snapshot { entries: true }).then(EntryIndex::default);
    let writer = match &target {
      Target::Writable(storage, _) => Some(*storage),
      Target::Snapshot { .. } => None,
    };
    if let Some(log) = &main {
      let mut cursor = Line::default();
      let mut start = cursor;
      while let Some(marker) = log
        .next(MAIN_FILE, &mut cursor, &mut buffer, cx, parse_main_marker)
        .await?
      {
        let bytes = cursor.offset - start.offset;
        let resolved = sides
          .resolve(fs, &marker, Some(&summary), bytes, cx)
          .await?;
        replay(memory, writer, index.as_mut(), start, marker, resolved)?;
        start = cursor;
      }
    }
    drop(sides.active);
    let Target::Writable(writer, check) = target else {
      return Ok(
        main
          .zip(index)
          .map(|(log, index)| SnapshotEntries { log, index }),
      );
    };
    if let Some(check) = check.filter(|_| summary.seq.is_some()) {
      let reader = crate::session::Session::new(Arc::new(memory.clone()));
      check(Box::new(reader)).await?;
    }
    check_cancelled(cx, MAIN_FILE)?;
    let main_repair = main
      .as_ref()
      .filter(|log| log.complete < log.size)
      .map(|log| log.complete);
    if let Some(log) = main {
      log.reader.close(cx).await;
    }
    writer
      .repair(&sides.files, sides.scratch, main_repair, cx)
      .await?;
    let mut state = writer.lock();
    state.current_only_documents = summary.current;
    state.live_task_sidecars.extend(
      summary
        .tasks
        .into_iter()
        .filter_map(|(id, live)| live.then_some(id)),
    );
    Ok(None)
  }

  async fn repair(
    &self,
    files: &[SideFile],
    scratch: Vec<String>,
    main: Option<usize>,
    cx: &Context,
  ) -> Result<(), StorageError> {
    let repairs = files
      .iter()
      .filter_map(|file| {
        file
          .repair
          .map(|size| (file.name.as_str(), file.path.as_str(), size))
      })
      .chain(main.map(|size| (MAIN_FILE, self.main_path.as_str(), size)));
    for (name, path, size) in repairs {
      self
        .fs
        .truncate_file(path, byte_size(size), cx)
        .await
        .map_err(|error| failed(error_from_file(format!("tail truncation of {name}"), error)))?;
    }
    for path in scratch {
      let _ = self.fs.remove(&path, REMOVE_FILE, cx).await;
    }
    if self.fsync
      && files.iter().any(|file| file.reclaim.is_some())
      && self.fs.flush_file(&self.main_path, cx).await.is_err()
    {
      return Ok(());
    }
    for file in files {
      let Some(range) = &file.reclaim else { continue };
      if range.is_empty() {
        let _ = self.fs.remove(&file.path, REMOVE_FILE, cx).await;
      } else if self
        .publish_staged(&file.name, &file.path, Staged::Recovered(range.clone()), cx)
        .await
      {
        self.lock().durable_entries.insert(file.name.clone());
      }
    }
    Ok(())
  }

  pub(super) async fn stage_range(
    &self,
    path: &str,
    temporary: &str,
    range: Range<usize>,
    cx: &Context,
  ) -> bool {
    let Ok(reader) = self
      .fs
      .open_binary_reader(path, OpenBinaryReaderOptions::default(), cx)
      .await
    else {
      return false;
    };
    let mut offset = range.start;
    while offset < range.end {
      let end = range.end.min(offset.saturating_add(CHUNK));
      let Ok(bytes) = read_range(&*reader, path, offset..end, cx).await else {
        return false;
      };
      let result = if offset == range.start {
        self.fs.write_file(temporary, &bytes, cx).await
      } else {
        self.fs.append_file(temporary, &bytes, cx).await
      };
      if result.is_err() {
        return false;
      }
      offset = end;
    }
    reader.close(cx).await;
    true
  }
}

fn replay(
  memory: &MemoryStorage,
  writer: Option<&JsonlStorage>,
  index: Option<&mut EntryIndex>,
  start: Line,
  marker: MainMarker,
  mut resolved: Vec<Resolved>,
) -> Result<(), StorageError> {
  let seq = marker.seq;
  let invalid = |cause: Cause| {
    failed(JsonlCorruptionError::caused(
      format!("Invalid committed state at sequence {seq}"),
      cause,
    ))
  };
  let batch = marker
    .writes
    .into_iter()
    .filter_map(|operation| decode_write(operation, &mut resolved))
    .map(|write| from_json::<StorageWrite>(&write))
    .collect::<Result<Vec<_>, _>>()
    .map_err(|error| invalid(Arc::new(error)))?;
  let seq = Seq::from_number(u64::try_from(seq).map_err(|error| invalid(Arc::new(error)))?);
  let prepared = memory
    .prepare_commit_owned(batch, Some(seq))
    .map_err(|error| invalid(Arc::new(error)))?;
  if let Some(writer) = writer {
    let mut state = writer.lock();
    if let Some(history) = &mut state.history {
      prepared.apply();
      history.push(HistoryCommit {
        seq,
        writes: prepared.into_writes(),
      });
    } else {
      if let Some(history) = &mut state.tree_history {
        history.push(seq, prepared.writes());
      }
      prepared.apply_owned();
    }
  } else {
    if let Some(index) = index {
      index.record(start, prepared.writes());
    }
    prepared.apply_snapshot();
  }
  Ok(())
}

#[derive(Default)]
struct EntryIndex {
  parents: HashMap<ConversationId, Option<ConversationParent>>,
  entries: HashMap<ConversationId, BTreeMap<EntryId, (Line, usize)>>,
}

impl EntryIndex {
  fn record(&mut self, start: Line, writes: &[StorageWrite]) {
    let mut ordinal = 0;
    for write in writes {
      match write {
        StorageWrite::Conversation { value } => {
          self.parents.insert(value.id, value.parent);
        }
        StorageWrite::Entry { value } => {
          self
            .entries
            .entry(value.conversation_id)
            .or_default()
            .insert(value.id, (start, ordinal));
          ordinal += 1;
        }
        _ => {}
      }
    }
  }

  fn lineage(
    &self,
    mut conversation: ConversationId,
  ) -> Result<Vec<(ConversationId, EntryId)>, StorageError> {
    let mut upper = EntryId::from_number(u64::MAX);
    let mut chain = Vec::new();
    loop {
      let parent = self
        .parents
        .get(&conversation)
        .ok_or_else(|| StorageError::request(format!("Unknown conversation: {conversation}")))?;
      if chain.len() == self.parents.len() {
        return Err(corruption("Conversation ancestry contains a cycle"));
      }
      chain.push((conversation, upper));
      let Some(parent) = parent else {
        return Ok(chain);
      };
      upper = upper.min(parent.at);
      conversation = parent.conversation_id;
    }
  }
}

pub(in crate::storage::jsonl) struct SnapshotEntries {
  log: Log,
  index: EntryIndex,
}

impl fmt::Debug for SnapshotEntries {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("SnapshotEntries")
      .field("conversations", &self.index.parents.len())
      .finish_non_exhaustive()
  }
}

impl SnapshotEntries {
  pub(in crate::storage::jsonl) async fn read(
    &self,
    conversation: ConversationId,
    cx: &Context,
    mut visit: impl FnMut(EntryRecord) -> bool + Send,
  ) -> Result<(), StorageError> {
    let mut buffer = Buffer::default();
    let mut current = None;
    let mut writes = Vec::new();
    for (segment, upper) in self.index.lineage(conversation)?.into_iter().rev() {
      let Some(entries) = self.index.entries.get(&segment) else {
        continue;
      };
      for (&id, &(line, ordinal)) in entries.range(..=upper) {
        check_cancelled(cx, MAIN_FILE)?;
        if current != Some(line) {
          writes.clear();
          let mut cursor = line;
          let marker = self
            .log
            .next(MAIN_FILE, &mut cursor, &mut buffer, cx, parse_main_marker)
            .await?
            .ok_or_else(|| corruption("Missing snapshot commit"))?;
          writes.extend(
            marker
              .writes
              .into_iter()
              .filter_map(|operation| match operation {
                MainOperation::Record(write) if type_of(&write) == Some("entry") => Some(write),
                _ => None,
              }),
          );
          current = Some(line);
        }
        let write = writes
          .get(ordinal)
          .ok_or_else(|| corruption("Missing snapshot entry"))?;
        let StorageWrite::Entry { value } = from_json(write).map_err(failed)? else {
          return Err(corruption("Invalid snapshot entry"));
        };
        if value.id != id || value.conversation_id != segment {
          return Err(corruption("Snapshot entry changed during read"));
        }
        if !visit(value) {
          return Ok(());
        }
      }
    }
    Ok(())
  }
}
