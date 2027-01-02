use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::storage::{read_session_document, SessionLocation};
use eukhe_durable::entries::{ASSISTANT_ENTRY, TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::storage::jsonl::{file_times, JsonlGeneration};
use eukhe_types::pi_ai::Message;

use super::info::{
  append_capped_search_text, SessionInfo, SESSION_LIST_SEARCH_TEXT_MAX_CHARS,
  SESSION_SCAN_CACHE_BYTES, SESSION_SCAN_MAX_CACHED_STATES,
};
use crate::session_usage::SessionUsageSummary;
use crate::worker::durable_host::meta::{Lineage, SessionMeta, SESSION_META_DOC};
use crate::workspace::session_scan::TextCapture;

#[must_use]
pub(crate) fn durable_storage_of(path: &Path) -> Option<PathBuf> {
  match SessionLocation::from_path(path.to_owned()).saved().ok()?? {
    SessionLocation::Durable(dir) => Some(dir),
    SessionLocation::Legacy(_) => None,
  }
}

#[must_use]
pub(crate) fn storage_session_path(path: &str) -> String {
  durable_storage_of(Path::new(path))
    .map_or_else(|| path.to_owned(), |dir| dir.to_string_lossy().into_owned())
}

#[must_use]
pub(crate) fn storage_modified(dir: &Path) -> Option<SystemTime> {
  file_times(dir).max()
}

pub(crate) fn block_on_storage<T: Send>(
  operation: impl Future<Output = T> + Send,
) -> std::io::Result<T> {
  std::thread::scope(|scope| {
    scope
      .spawn(|| {
        tokio::runtime::Builder::new_current_thread()
          .enable_all()
          .build()
          .map(|runtime| runtime.block_on(operation))
      })
      .join()
  })
  .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[must_use]
pub(crate) fn read_durable_session_info_blocking(dir: &Path) -> Option<SessionInfo> {
  block_on_storage(read_durable_session_info(dir, &BACKGROUND_CONTEXT))
    .map_err(|error| {
      eprintln!("eukhe-daemon: starting a session storage reader failed: {error}");
    })
    .ok()
    .flatten()
}

async fn storage_metadata(location: &SessionLocation, cx: &Context) -> Option<SessionMeta> {
  (read_session_document(location, &SESSION_META_DOC, (), cx).await).map_or_else(
    |error| {
      eprintln!(
        "eukhe-daemon: reading the session metadata of {} failed: {error}",
        location.path().display()
      );
      None
    },
    |meta| Some(meta.unwrap_or_default()),
  )
}

pub(crate) async fn read_durable_lineage(dir: &Path, cx: &Context) -> Option<Lineage> {
  let location = SessionLocation::Durable(dir.to_path_buf());
  let meta = storage_metadata(&location, cx).await?;
  Some(Lineage {
    parent_session_path: storage_session_path(meta.parent_session_path.as_deref()?),
    parent_session_id: meta.parent_session_id,
    parent_active_session_id: meta.parent_active_session_id,
    rlm_depth: meta.rlm_depth.unwrap_or(0),
    worker: meta.worker,
  })
}

struct CachedInfo {
  capture: TextCapture,
  generation: JsonlGeneration,
  info: SessionInfo,
  ordinal: u64,
  bytes: usize,
}

#[derive(Default)]
struct DurableInfoCache {
  rows: HashMap<PathBuf, CachedInfo>,
  next_ordinal: u64,
  bytes: usize,
}

impl DurableInfoCache {
  fn get(
    &self,
    dir: &Path,
    generation: &JsonlGeneration,
    capture: TextCapture,
  ) -> Option<SessionInfo> {
    self
      .rows
      .get(dir)
      .filter(|cached| cached.capture == capture && cached.generation == *generation)
      .map(|cached| cached.info.clone())
  }

  fn store(
    &mut self,
    dir: &Path,
    generation: JsonlGeneration,
    info: &SessionInfo,
    capture: TextCapture,
  ) {
    if let Some(old) = self.rows.remove(dir) {
      self.bytes -= old.bytes;
    }
    let bytes = dir.as_os_str().len() + generation.retained_bytes() + info.retained_bytes();
    if bytes > SESSION_SCAN_CACHE_BYTES {
      return;
    }
    self.bytes += bytes;
    let ordinal = self.next_ordinal;
    self.next_ordinal += 1;
    self.rows.insert(
      dir.to_path_buf(),
      CachedInfo {
        capture,
        generation,
        info: info.clone(),
        bytes,
        ordinal,
      },
    );
    while self.rows.len() > SESSION_SCAN_MAX_CACHED_STATES || self.bytes > SESSION_SCAN_CACHE_BYTES
    {
      let oldest = self
        .rows
        .iter()
        .min_by_key(|(_, cached)| cached.ordinal)
        .map(|(dir, _)| dir.clone());
      if let Some(old) = oldest.and_then(|path| self.rows.remove(&path)) {
        self.bytes -= old.bytes;
      }
    }
  }
}

static DURABLE_INFO_CACHE: LazyLock<Mutex<DurableInfoCache>> =
  LazyLock::new(|| Mutex::new(DurableInfoCache::default()));

fn durable_info_cache() -> std::sync::MutexGuard<'static, DurableInfoCache> {
  DURABLE_INFO_CACHE
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
}

pub(crate) async fn read_durable_session_info(dir: &Path, cx: &Context) -> Option<SessionInfo> {
  read_durable_info(dir, cx, TextCapture::Search).await
}

impl SessionInfo {
  pub(crate) async fn read_durable_summary(dir: &Path, cx: &Context) -> Option<Self> {
    read_durable_info(dir, cx, TextCapture::Summary).await
  }
}

async fn read_durable_info(dir: &Path, cx: &Context, capture: TextCapture) -> Option<SessionInfo> {
  let cached = durable_info_cache()
    .rows
    .get(dir)
    .is_some_and(|row| row.capture == capture);
  if cached {
    if let Ok(Some(generation)) = JsonlGeneration::current(dir).await {
      if let Some(info) = durable_info_cache().get(dir, &generation, capture) {
        return Some(info);
      }
    }
  }
  let location = SessionLocation::Durable(dir.to_path_buf());
  let mut fold = TranscriptFold::default();
  let read = location
    .read_main_with_document(&SESSION_META_DOC, cx, |entry| {
      let kind = entry.kind.as_str();
      if kind == USER_ENTRY.kind()
        || kind == ASSISTANT_ENTRY.kind()
        || kind == TOOL_RESULT_ENTRY.kind()
      {
        if let Some(message) = entry.model.as_deref().and_then(<[Message]>::first) {
          fold.message(message, capture);
        }
      }
      true
    })
    .await;
  let (agent, meta, generation) = match read {
    Ok(read) => read,
    Err(error) => {
      eprintln!(
        "eukhe-daemon: reading the session storage {} failed: {error}",
        dir.display()
      );
      return None;
    }
  };
  let meta = meta.unwrap_or_default();
  let modified_ms = fold.last_activity_ms.or_else(|| {
    storage_modified(dir)
      .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
      .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
  });
  let modified = modified_ms.map_or_default(crate::util::iso_from_unix_ms);
  let usage = fold.usage();
  let model = agent
    .model
    .map(|model| (model.provider, model.model_id))
    .or(fold.model);
  let info = SessionInfo {
    path: dir.to_path_buf(),
    id: dir
      .file_name()
      .map_or_default(|name| name.to_string_lossy().into_owned()),
    cwd: agent.cwd.unwrap_or_default(),
    name: meta
      .name
      .as_deref()
      .map(str::trim)
      .filter(|name| !name.is_empty())
      .map(str::to_string),
    state: Some(if meta.archived { "archived" } else { "active" }.to_string()),
    model,
    thinking_level: agent.thinking_level.map(|level| level.as_str().to_string()),
    parent_session_path: meta
      .parent_session_path
      .as_deref()
      .map(storage_session_path),
    rlm_depth: meta.rlm_depth.unwrap_or(0),
    created: fold
      .first_activity_ms
      .or(modified_ms)
      .map_or_default(crate::util::iso_from_unix_ms),
    modified,
    message_count: fold.message_count,
    first_message: if fold.first_message.is_empty() {
      "(no messages)".to_string()
    } else {
      fold.first_message
    },
    all_messages_text: fold.all_messages_text,
    usage,
    deleted_descendant_usage: None,
  };
  durable_info_cache().store(dir, generation, &info, capture);
  Some(info)
}

#[derive(Default)]
struct TranscriptFold {
  message_count: usize,
  first_message: String,
  all_messages_text: String,
  search_text_chars: usize,
  first_activity_ms: Option<u64>,
  last_activity_ms: Option<u64>,
  model: Option<(String, String)>,
  input_tokens: u64,
  output_tokens: u64,
  cost: f64,
}

impl TranscriptFold {
  fn message(&mut self, message: &Message, capture: TextCapture) {
    self.message_count += 1;
    let mut first_user = false;
    let (timestamp, content) = match message {
      Message::User(user) => {
        first_user = self.first_message.is_empty();
        (user.timestamp, &user.content as &dyn MessageContent)
      }
      Message::Assistant(assistant) => {
        let provider = assistant.provider.as_str();
        let model_id: &str = &assistant.model;
        let unchanged = self
          .model
          .as_ref()
          .is_some_and(|(provider_now, model_now)| {
            provider_now.as_str() == provider && model_now.as_str() == model_id
          });
        if !unchanged {
          self.model = Some((provider.to_owned(), model_id.to_owned()));
        }
        let usage = &assistant.usage;
        self.input_tokens = self
          .input_tokens
          .saturating_add(usage.input)
          .saturating_add(usage.cache_read)
          .saturating_add(usage.cache_write);
        self.output_tokens = self.output_tokens.saturating_add(usage.output);
        self.cost += usage.cost.total;
        (
          assistant.timestamp,
          &assistant.content as &dyn MessageContent,
        )
      }
      Message::System(_) | Message::ToolResult(_) => return,
    };
    let search =
      capture == TextCapture::Search && self.search_text_chars < SESSION_LIST_SEARCH_TEXT_MAX_CHARS;
    if timestamp > 0 {
      self.first_activity_ms = Some(
        self
          .first_activity_ms
          .map_or(timestamp, |first| first.min(timestamp)),
      );
      self.last_activity_ms = Some(
        self
          .last_activity_ms
          .map_or(timestamp, |last| last.max(timestamp)),
      );
    }
    if first_user || search {
      let text = content.content_text(" ");
      if search {
        self.search_text_chars =
          append_capped_search_text(&mut self.all_messages_text, &text, self.search_text_chars);
      }
      if first_user {
        self.first_message = text.into_owned();
      }
    }
  }

  fn usage(&self) -> Option<SessionUsageSummary> {
    (self.input_tokens > 0 || self.output_tokens > 0 || self.cost != 0.0).then_some(
      SessionUsageSummary {
        input_tokens: self.input_tokens,
        output_tokens: self.output_tokens,
        cost: self.cost,
      },
    )
  }
}
