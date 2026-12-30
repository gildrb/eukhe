use eukhe_types::daemon::{
  ChatViewReply, ChatViewSnapshot, MemoryReply, MemoryStatusSnapshot, CHAT_VIEW_CAPABILITY,
  MEMORY_CAPABILITY,
};

use super::{
  AgentView, ChatEntry, DaemonCommand, Duration, Map, SessionUi, StatusKind, UI_REQUEST_TIMEOUT_MS,
};
use eukhe_client::daemon_client::DaemonClient;

#[derive(Debug, thiserror::Error)]
pub(crate) enum UiFetchError {
  #[error("{name} did not answer within {UI_REQUEST_TIMEOUT_MS} ms")]
  Timeout { name: &'static str },
  #[error("malformed {name} reply: {source}")]
  Malformed {
    name: &'static str,
    #[source]
    source: serde_json::Error,
  },
  #[error("{0:#}")]
  Daemon(#[source] anyhow::Error),
}

pub(crate) struct ChatViewUpdate {
  pub epoch: u64,
  pub view: Option<Result<Option<ChatViewSnapshot>, UiFetchError>>,
  pub memory: Option<Result<Option<MemoryStatusSnapshot>, UiFetchError>>,
}

pub(super) async fn fetch<T: serde::de::DeserializeOwned>(
  client: &DaemonClient,
  request: DaemonCommand,
  name: &'static str,
) -> Result<T, UiFetchError> {
  let fetched = tokio::time::timeout(
    Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
    client.request_ok(request),
  )
  .await;
  match fetched {
    Ok(Ok(data)) => {
      serde_json::from_value::<T>(data).map_err(|source| UiFetchError::Malformed { name, source })
    }
    Ok(Err(error)) => Err(UiFetchError::Daemon(error)),
    Err(_) => Err(UiFetchError::Timeout { name }),
  }
}

impl SessionUi {
  pub(super) fn spawn_chat_view_fetch(&mut self) {
    let wants_view = self.client.supports_server_capability(CHAT_VIEW_CAPABILITY);
    let wants_memory = self.client.supports_server_capability(MEMORY_CAPABILITY);
    if !wants_view && !wants_memory {
      return;
    }
    self.chat_view_epoch += 1;
    let epoch = self.chat_view_epoch;
    let updates = self.chat_view_updates.clone();
    let client = self.client.clone();
    let active_session_id = self.active_session_id.clone();
    tokio::spawn(async move {
      let view = async {
        if !wants_view {
          return None;
        }
        let request = DaemonCommand::GetChatView {
          id: None,
          active_session_id: active_session_id.clone(),
          rest: Map::default(),
        };
        Some(
          fetch::<ChatViewReply>(&client, request, "get_chat_view")
            .await
            .map(|reply| reply.view),
        )
      };
      let memory = async {
        if !wants_memory {
          return None;
        }
        let request = DaemonCommand::GetMemory {
          id: None,
          active_session_id: active_session_id.clone(),
          zoom: None,
          rest: Map::default(),
        };
        Some(
          fetch::<MemoryReply>(&client, request, "get_memory")
            .await
            .map(|reply| reply.memory.map(|memory| memory.status)),
        )
      };
      let (view, memory) = tokio::join!(view, memory);
      let _ = updates.send(ChatViewUpdate {
        epoch,
        view,
        memory,
      });
    });
  }

  pub(crate) fn apply_chat_view(&mut self, update: ChatViewUpdate, view: &mut AgentView) {
    if update.epoch < self.chat_view_epoch {
      return;
    }
    match update.view {
      Some(Ok(Some(snapshot))) if snapshot.lines > 0 || snapshot.messages > 0 => {
        view.push_entry(ChatEntry::ChatView(Box::new(snapshot)));
        self.last_status_index = None;
        self.dirty = true;
      }
      Some(Ok(Some(_) | None)) | None => {}
      Some(Err(error)) => {
        self.note_as(
          &format!("Chat view unavailable: {error}"),
          StatusKind::Warning,
          view,
        );
      }
    }
    match update.memory {
      Some(Ok(Some(status))) => self.set_memory_gauge(
        crate::transcript::memory_block::MemoryGauge::seeded(status.view_bytes),
        view,
      ),
      Some(Ok(None)) | None => {}
      Some(Err(error)) => {
        self.note_as(
          &format!("Chat memory status unavailable: {error}"),
          StatusKind::Warning,
          view,
        );
      }
    }
  }
}
