use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::pi_ai::{JsonValue, ProviderEnv};
use futures::StreamExt;
use reqwest::header::HeaderMap;
use tokio::sync::mpsc;

use crate::utils::abort::abort_wait;
use crate::utils::diagnostics::{format_thrown_value, ErrorObject, Thrown};
use crate::utils::headers::headers_to_record;
use crate::utils::js::number_to_js_string;
use crate::utils::sleep::timer_duration;

use super::errors::{
  aborted_error, codex_protocol_error, extract_websocket_close_error, extract_websocket_error,
};
use super::events::EventSource;

pub(crate) const DEFAULT_WEBSOCKET_CONNECT_TIMEOUT_MS: f64 = 15_000.0;

pub(crate) const READY_STATE_OPEN: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WebSocketData {
  Text(String),
  Binary(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WebSocketEvent {
  Open,
  Message(WebSocketData),
  Error {
    message: Option<String>,
  },
  Close {
    code: Option<u16>,
    reason: Option<String>,
    was_clean: Option<bool>,
  },
}

pub(crate) struct WebSocketListener {
  receiver: mpsc::UnboundedReceiver<WebSocketEvent>,
}

impl WebSocketListener {
  pub(crate) async fn next(&mut self) -> WebSocketEvent {
    if let Some(event) = self.receiver.recv().await {
      event
    } else {
      std::future::pending().await
    }
  }
}

type Subscription = (
  mpsc::UnboundedSender<WebSocketEvent>,
  crate::utils::response_body::StreamBudget,
);

#[derive(Debug, Default)]
pub(crate) struct WebSocketListeners {
  senders: Mutex<Vec<Subscription>>,
}

impl WebSocketListeners {
  pub(crate) fn subscribe(&self) -> WebSocketListener {
    let (sender, receiver) = mpsc::unbounded_channel();
    self
      .senders
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push((sender, crate::utils::response_body::StreamBudget::default()));
    WebSocketListener { receiver }
  }

  pub(crate) fn dispatch(&self, event: &WebSocketEvent) {
    self
      .senders
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .retain_mut(|(sender, budget)| {
        if sender.is_closed() {
          return false;
        }
        let len = match event {
          WebSocketEvent::Message(WebSocketData::Text(text)) => text.len(),
          WebSocketEvent::Message(WebSocketData::Binary(bytes)) => bytes.len(),
          WebSocketEvent::Error { message } => message.as_ref().map_or(0, String::len),
          WebSocketEvent::Close { reason, .. } => reason.as_ref().map_or(0, String::len),
          WebSocketEvent::Open => 0,
        };
        let result = if len > crate::utils::response_body::MAX_EVENT_BYTES {
          Err(crate::utils::response_body::BodyError::TooLarge(
            crate::utils::response_body::MAX_EVENT_BYTES,
          ))
        } else {
          budget.charge(len + size_of::<WebSocketEvent>())
        };
        if let Err(error) = result {
          let _ = sender.send(WebSocketEvent::Error {
            message: Some(error.to_string()),
          });
          return false;
        }
        sender.send(event.clone()).is_ok()
      });
  }
}

pub(crate) trait WebSocketLike: Send + Sync {
  fn send(&self, data: String) -> Result<(), Thrown>;
  fn close(&self, code: u16, reason: &str);
  fn ready_state(&self) -> Option<u16>;
  fn listen(&self) -> WebSocketListener;
}

pub(crate) type WebSocketConstructor = Arc<
  dyn Fn(
      &str,
      IndexMap<String, String>,
      Option<&ProviderEnv>,
    ) -> Result<Arc<dyn WebSocketLike>, Thrown>
    + Send
    + Sync,
>;

#[cfg(test)]
static WEBSOCKET_CONSTRUCTOR_OVERRIDE: Mutex<Option<WebSocketConstructor>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_websocket_constructor(constructor: Option<WebSocketConstructor>) {
  *WEBSOCKET_CONSTRUCTOR_OVERRIDE
    .lock()
    .unwrap_or_else(PoisonError::into_inner) = constructor;
}

fn get_websocket_constructor() -> WebSocketConstructor {
  #[cfg(test)]
  if let Some(constructor) = WEBSOCKET_CONSTRUCTOR_OVERRIDE
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clone()
  {
    return constructor;
  }
  Arc::new(|url, headers, env| {
    super::tungstenite_socket::TungsteniteWebSocket::connect(url, headers, env)
  })
}

pub(crate) fn close_websocket_silently(socket: &dyn WebSocketLike, code: u16, reason: &str) {
  socket.close(code, reason);
}

pub(crate) fn is_websocket_reusable(socket: &dyn WebSocketLike) -> bool {
  socket
    .ready_state()
    .is_none_or(|state| state == READY_STATE_OPEN)
}

async fn timeout_wait(ms: f64) {
  if ms > 0.0 {
    tokio::time::sleep(timer_duration(ms)).await;
  } else {
    std::future::pending::<()>().await;
  }
}

pub(crate) async fn connect_websocket(
  url: &str,
  headers: &HeaderMap,
  signal: Option<&AbortSignal>,
  connect_timeout_ms: Option<f64>,
  env: Option<&ProviderEnv>,
) -> Result<Arc<dyn WebSocketLike>, Thrown> {
  let connect_timeout_ms = connect_timeout_ms.unwrap_or(DEFAULT_WEBSOCKET_CONNECT_TIMEOUT_MS);
  let constructor = get_websocket_constructor();

  let socket = constructor(url, headers_to_record(headers), env)?;
  let mut listener = socket.listen();
  let timeout = timeout_wait(connect_timeout_ms);
  tokio::pin!(timeout);
  let outcome = loop {
    tokio::select! {
        biased;
        () = abort_wait(signal) => {
            close_websocket_silently(socket.as_ref(), 1000, "aborted");
            break Err(aborted_error());
        }
        event = listener.next() => match event {
            WebSocketEvent::Open => break Ok(()),
            WebSocketEvent::Error { message } => break Err(extract_websocket_error(message.as_deref())),
            WebSocketEvent::Close { code, reason, .. } => {
                break Err(extract_websocket_close_error(code, reason.as_deref()));
            }
            WebSocketEvent::Message(_) => {}
        },
        () = &mut timeout => {
            close_websocket_silently(socket.as_ref(), 1000, "connect_timeout");
            break Err(ErrorObject::new(format!(
                "WebSocket connect timeout after {}ms",
                number_to_js_string(connect_timeout_ms)
            ))
            .thrown());
        }
    }
  };
  drop(listener);
  outcome.map(|()| socket)
}

fn websocket_item(event: WebSocketEvent) -> Option<Result<JsonValue, Thrown>> {
  match event {
    WebSocketEvent::Open => None,
    WebSocketEvent::Message(data) => {
      let text = match &data {
        WebSocketData::Text(text) => Cow::Borrowed(text.as_str()),
        WebSocketData::Binary(bytes) => String::from_utf8_lossy(bytes),
      };
      if text.is_empty() {
        return None;
      }
      Some(serde_json::from_str(&text).map_err(|cause| {
        codex_protocol_error(format!(
          "Invalid Codex WebSocket JSON: {}",
          format_thrown_value(&crate::utils::diagnostics::thrown(cause))
        ))
      }))
    }
    WebSocketEvent::Error { message } => Some(Err(extract_websocket_error(message.as_deref()))),
    WebSocketEvent::Close { code, reason, .. } => {
      Some(Err(extract_websocket_close_error(code, reason.as_deref())))
    }
  }
}

pub(crate) fn parse_websocket(
  socket: &dyn WebSocketLike,
  signal: Option<AbortSignal>,
) -> EventSource {
  let listener = socket.listen();
  futures::stream::try_unfold((listener, signal), |(mut listener, signal)| async move {
    loop {
      if signal.as_ref().is_some_and(AbortSignal::aborted) {
        return Err(aborted_error());
      }
      let event = tokio::select! {
          biased;
          () = abort_wait(signal.as_ref()) => return Err(aborted_error()),
          event = listener.next() => event,
      };
      let Some(item) = websocket_item(event) else {
        continue;
      };
      if signal.as_ref().is_some_and(AbortSignal::aborted) {
        return Err(aborted_error());
      }
      return item.map(|event| Some((event, (listener, signal))));
    }
  })
  .boxed()
}
