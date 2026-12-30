use crate::render::style::Modifier;
use tokio::sync::{mpsc, oneshot};

use crate::input::keybindings::KeybindingsManager;
use crate::input::search_input::SearchInput;
use crate::panels::menu_panel::{
  hint_row, key_hint, login_field_row, scrub_controls, search_field_plain_row,
};
use crate::preferences::provider_auth::ProviderAuthOutcome;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

mod render;

pub(crate) use render::auth_actions_row;
#[cfg(test)]
use render::verification_code;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteStyle {
  Visible,
  Masked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastePromptTone {
  Muted,
  Text,
}

pub enum AuthPanelRequest {
  Progress {
    message: String,
  },
  Waiting {
    message: String,
  },
  AuthUrl {
    url: String,
    instructions: Option<String>,
  },
  Notice {
    message: String,
  },
  PastePrompt {
    prompt: String,
    tone: PastePromptTone,
    style: PasteStyle,
    allow_empty: bool,
    reply: oneshot::Sender<Option<String>>,
  },
  ProviderSettled {
    provider: String,
    outcome: ProviderAuthOutcome,
  },
  McpSettled {
    note: String,
  },
}

#[derive(Clone)]
pub struct FlowCancel {
  flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
  wake: std::sync::Arc<tokio::sync::watch::Sender<bool>>,
}

impl std::fmt::Debug for FlowCancel {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("FlowCancel").finish()
  }
}

impl FlowCancel {
  fn new() -> Self {
    FlowCancel {
      flag: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
      wake: std::sync::Arc::new(tokio::sync::watch::channel(false).0),
    }
  }

  #[must_use]
  pub fn cancelled(&self) -> bool {
    self.flag.load(std::sync::atomic::Ordering::Relaxed)
  }

  pub(crate) fn flag_arc(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    std::sync::Arc::clone(&self.flag)
  }

  pub(crate) fn mark(&self) {
    self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = self.wake.send(true);
  }

  async fn wait(&self) {
    let mut marked = self.wake.subscribe();
    while !self.cancelled() {
      if marked.changed().await.is_err() {
        return;
      }
    }
  }
}

#[derive(Clone)]
pub struct AuthPanelHandle {
  tx: mpsc::UnboundedSender<AuthPanelRequest>,
  cancel: FlowCancel,
}

impl AuthPanelHandle {
  #[must_use]
  pub fn new(tx: mpsc::UnboundedSender<AuthPanelRequest>) -> Self {
    AuthPanelHandle {
      tx,
      cancel: FlowCancel::new(),
    }
  }

  #[must_use]
  pub fn cancelled(&self) -> bool {
    self.cancel.cancelled()
  }

  #[must_use]
  pub fn cancel_signal(&self) -> FlowCancel {
    self.cancel.clone()
  }

  #[must_use]
  pub fn cancel_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    self.cancel.flag_arc()
  }

  pub fn send(&self, request: AuthPanelRequest) {
    let _ = self.tx.send(request);
  }

  pub fn progress(&self, message: impl Into<String>) {
    self.send(AuthPanelRequest::Progress {
      message: message.into(),
    });
  }

  pub fn waiting(&self, message: impl Into<String>) {
    self.send(AuthPanelRequest::Waiting {
      message: message.into(),
    });
  }

  pub fn auth_url(&self, url: &str, instructions: Option<&str>) {
    self.send(AuthPanelRequest::AuthUrl {
      url: url.to_string(),
      instructions: instructions.map(str::to_string),
    });
  }

  pub fn notice(&self, message: impl Into<String>) {
    self.send(AuthPanelRequest::Notice {
      message: message.into(),
    });
  }

  pub async fn paste_prompt(
    &self,
    prompt: &str,
    tone: PastePromptTone,
    style: PasteStyle,
  ) -> Option<String> {
    self.paste_prompt_with(prompt, tone, style, false).await
  }

  pub async fn paste_prompt_allow_empty(
    &self,
    prompt: &str,
    tone: PastePromptTone,
    style: PasteStyle,
  ) -> Option<String> {
    self.paste_prompt_with(prompt, tone, style, true).await
  }

  async fn paste_prompt_with(
    &self,
    prompt: &str,
    tone: PastePromptTone,
    style: PasteStyle,
    allow_empty: bool,
  ) -> Option<String> {
    if self.cancelled() {
      return None;
    }
    let (reply, answer) = oneshot::channel();
    self.send(AuthPanelRequest::PastePrompt {
      prompt: prompt.to_string(),
      tone,
      style,
      allow_empty,
      reply,
    });
    tokio::select! {
        answered = answer => answered.unwrap_or(None),
        () = self.cancelled_wait() => None,
    }
  }

  async fn cancelled_wait(&self) {
    self.cancel.wait().await;
  }
}

impl std::fmt::Debug for AuthPanelHandle {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("AuthPanelHandle").finish()
  }
}

const TOKEN_PLACEHOLDER: &str = "Paste token";

pub(crate) const PASTE_PLACEHOLDER: &str = "Paste value";

const EMPTY_VALUE_NOTICE: &str = "The value cannot be empty.";

const BROWSER_DEFAULT_INSTRUCTIONS: &str = "Complete the sign-in in your browser.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyStatus {
  Copied,
  Requested,
  Failed,
}

fn is_printable_key(key: &str) -> bool {
  let mut chars = key.chars();
  matches!(chars.next(), Some(c) if !c.is_control()) && chars.next().is_none()
}

#[derive(Debug)]
pub struct AuthPanel {
  title: String,
  progress: Vec<String>,
  progress_open: bool,
  auth_url: Option<String>,
  auth_instructions: Option<String>,
  notice: Option<String>,
  waiting: Option<String>,
  input: PanelInput,
  copy_status: Option<CopyStatus>,
  flow_cancel: Option<FlowCancel>,
}

#[derive(Debug)]
enum PanelInput {
  Working,
  Paste {
    prompt: String,
    tone: PastePromptTone,
    style: PasteStyle,
    allow_empty: bool,
    field: SearchInput,
    reply: Option<oneshot::Sender<Option<String>>>,
  },
}

impl AuthPanel {
  pub fn new(title: impl Into<String>) -> Self {
    AuthPanel {
      title: scrub_controls(&title.into()),
      progress: Vec::new(),
      progress_open: false,
      auth_url: None,
      auth_instructions: None,
      notice: None,
      waiting: None,
      input: PanelInput::Working,
      copy_status: None,
      flow_cancel: None,
    }
  }

  pub fn set_cancel_signal(&mut self, cancel: FlowCancel) {
    self.flow_cancel = Some(cancel);
  }

  #[must_use]
  pub fn title(&self) -> &str {
    &self.title
  }

  pub fn push_progress(&mut self, message: &str) {
    if !self.content_open() {
      self.progress_open = true;
    }
    self.progress.push(scrub_controls(message));
  }

  pub fn push_waiting(&mut self, message: &str) {
    self.waiting = Some(scrub_controls(message));
  }

  fn content_open(&self) -> bool {
    self.progress_open
      || self.waiting.is_some()
      || self.auth_url.is_some()
      || !matches!(self.input, PanelInput::Working)
  }

  pub fn show_auth_url(&mut self, url: String, instructions: Option<String>) {
    self.auth_url = Some(url);
    self.auth_instructions = instructions;
    self.progress.clear();
    self.progress_open = false;
    self.copy_status = None;
    self.input = PanelInput::Working;
    self.notice = None;
    self.waiting = None;
  }

  pub fn show_notice(&mut self, message: &str) {
    self.progress.clear();
    self.progress_open = false;
    self.notice = Some(scrub_controls(message));
  }

  pub fn mount_paste(
    &mut self,
    prompt: &str,
    tone: PastePromptTone,
    style: PasteStyle,
    allow_empty: bool,
    reply: oneshot::Sender<Option<String>>,
  ) {
    self.input = PanelInput::Paste {
      prompt: scrub_controls(prompt),
      tone,
      style,
      allow_empty,
      field: SearchInput::new(),
      reply: Some(reply),
    };
    self.copy_status = None;
  }

  pub(crate) fn handle_key(
    &mut self,
    key: &str,
    kb: &KeybindingsManager,
    sink: &mut crate::input::clipboard::OscSink,
  ) {
    let matches = kb.matcher(key);
    if matches!(self.input, PanelInput::Working) && matches("tui.select.cancel") {
      self.mark_flow_cancelled();
      return;
    }
    if self.auth_url.is_some()
      && matches("app.clipboard.copyLoginUrl")
      && !(matches!(self.input, PanelInput::Paste { .. }) && is_printable_key(key))
    {
      self.copy_auth_url(sink);
      return;
    }
    let mut answered = false;
    match &mut self.input {
      PanelInput::Working => {}
      PanelInput::Paste {
        field,
        style,
        allow_empty,
        reply,
        ..
      } => {
        if matches("tui.select.cancel") {
          if let Some(reply) = reply.take() {
            let _ = reply.send(None);
          }
          self.mark_flow_cancelled();
          answered = true;
        } else if matches("tui.select.confirm") {
          let value = field.value().trim();
          if value.is_empty() && !*allow_empty {
            if *style == PasteStyle::Masked {
              self.notice = Some(EMPTY_VALUE_NOTICE.to_string());
            }
          } else if let Some(reply) = reply.take() {
            let _ = reply.send(Some(value.to_owned()));
            answered = true;
          }
        } else {
          field.handle_key(key, kb);
        }
      }
    }
    if answered {
      self.input = PanelInput::Working;
      self.notice = None;
    }
  }

  fn copy_auth_url(&mut self, sink: &mut crate::input::clipboard::OscSink) {
    let Some(url) = self.auth_url.as_deref() else {
      return;
    };
    let url = scrub_controls(url).replace('\n', "");
    self.copy_status = match crate::input::clipboard::copy_to_clipboard(&url, sink) {
      Ok(crate::input::clipboard::CopyOutcome::Confirmed) => Some(CopyStatus::Copied),
      Ok(crate::input::clipboard::CopyOutcome::Requested) => Some(CopyStatus::Requested),
      Err(_) => Some(CopyStatus::Failed),
    };
  }

  pub fn handle_paste(&mut self, text: &str) {
    match &mut self.input {
      PanelInput::Working => {}
      PanelInput::Paste { field, .. } => field.paste(text),
    }
  }

  fn mark_flow_cancelled(&self) {
    if let Some(cancel) = &self.flow_cancel {
      cancel.mark();
    }
  }
}

#[cfg(test)]
mod tests;
