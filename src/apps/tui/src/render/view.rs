use crate::input::editor::Editor;
use crate::preferences::theme::Theme;
use crate::status::chrome::ChromeState;
use crate::transcript::chat::{ChatEntry, CompactionState, Detail, WorkingState};
use crate::transcript::session::TranscriptItem;
use crate::Line;

pub(crate) mod editor_surface;
mod frame;
mod layout;
pub(crate) mod ledger;
mod panels;
mod rows;
pub(crate) mod stack;
mod streaming;
mod viewport;

pub use frame::{ChatFrame, FrameStart, TranscriptBreak};
pub use viewport::{ScrollAmount, ScrollRequest, SelectionKey};

pub struct AgentView {
  pub theme: Theme,
  pub code_block_indent: String,
  pub editor: Editor,
  pub chrome: ChromeState,
  pub queued: crate::transcript::queued::QueuedMessages,
  pub queue_selected: Option<crate::transcript::queued::QueueSelectionItem>,
  pub chat: Vec<ChatEntry>,
  pub pending_bash: Vec<crate::transcript::bash_card::BashExecutionCard>,
  pub detail: Detail,
  /// Per-block thinking timing and token counts, keyed by entry and block index.
  pub thinking_meta: std::collections::HashMap<(usize, usize), (Option<u64>, u64)>,
  /// Thinking blocks toggled open per block regardless of detail level.
  pub expanded_thinking: std::collections::HashSet<(usize, usize)>,
  /// Round-robin cursor for Ctrl+T per-block thinking toggles.
  pub thinking_cursor: usize,
  pub working: Option<WorkingState>,
  pub compaction: Option<CompactionState>,
  pub compaction_generation: u64,
  pub pulse_frame: usize,
  pub working_since: Option<std::time::Instant>,
  pub retry: Option<crate::transcript::chat::RetryState>,
  pub quota_park: Option<crate::status::activity::QuotaPark>,
  pub waiting_on: Option<crate::status::activity::WaitingOn>,
  pub agents_panel: crate::agents::agents_panel::AgentsPanel,
  pub pinned_agents: crate::agents::agents_panel::PinnedAgents,
  pub stuck_after_secs: u64,
  pub model_hub: Option<crate::panels::model_hub::ModelHub>,
  pub scoped_models: Option<crate::panels::scoped_models::ScopedModelsSelector>,
  pub tree_selector: Option<crate::panels::tree_selector::TreeSelector>,
  pub confirm: Option<crate::panels::confirm::ConfirmPanel>,
  pub provider_auth: Option<crate::preferences::provider_auth::ProviderAuthSelector>,
  pub auth_panel: Option<crate::panels::auth_panel::AuthPanel>,
  pub fork_selector: Option<crate::panels::user_message_selector::UserMessageSelector>,
  pub effort_picker: Option<crate::panels::effort_picker::EffortPicker>,
  pub workflow_size_picker: Option<crate::panels::workflow_size_picker::WorkflowSizePicker>,
  pub mcp_view: Option<crate::panels::mcp_view::McpView>,
  pub factory_view: Option<crate::panels::factory_view::FactoryView>,
  pub workflow_view: Option<crate::panels::workflow_view::WorkflowView>,
  pub heartbeats_picker: Option<crate::panels::heartbeats_picker::HeartbeatsPicker>,
  pub bash_view: Option<crate::panels::bash_view::BashView>,
  pub reload_box: Option<String>,
  pub side_pane: Option<crate::transcript::side_question::SideQuestionPane>,
  pub worker_pane: Option<crate::agents::worker_pane::WorkerPane>,
  pub tty_pane: Option<crate::terminal::tty_pane::TtyPane>,
  pub settings_menu: Option<crate::panels::settings_menu::SettingsMenu>,
  pub info_panel: Option<crate::panels::info_panel::InfoPanel>,
  pub memory_tree: Option<crate::panels::memory_tree::MemoryTreeView>,
  pub show_images: bool,
  pub(crate) previews: crate::terminal::terminal_image::Previews,
  pub show_hardware_cursor: bool,
  pub show_speed: bool,
  pub splash_suppressed: bool,
  pub quiet_startup: bool,
  terminal_rows: u16,
  dock_cursor: Option<(usize, usize)>,
  ledger: ledger::Ledger,
  scrollback: frame::Scrollback,
  fullscreen_shape: Option<frame::RenderShape>,
  paces: std::collections::HashMap<usize, crate::status::pace::Pace>,
  pub pace_rate: crate::status::pace::PaceRate,
  loader_held_by_pace: Option<WorkingState>,
  md_caches: std::cell::RefCell<std::collections::HashMap<usize, streaming::StreamingRender>>,
  pub toasts: crate::status::toast::Toasts,
  pub screen_mode: crate::terminal::screen_mode::ScreenMode,
  pub layout: crate::status::studio::Layout,
  viewport: viewport::Viewport,
}

fn chunk_selection(
  selection: Option<((usize, usize), (usize, usize))>,
  source_line: usize,
  source_start: usize,
  text: &str,
) -> Option<(usize, usize)> {
  let ((start_line, start_col), (end_line, end_col)) = selection?;
  if source_line < start_line || source_line > end_line {
    return None;
  }
  let chunk_chars = text.chars().count();
  let lo = if source_line == start_line {
    start_col.saturating_sub(source_start)
  } else {
    0
  };
  let hi = if source_line == end_line {
    end_col.saturating_sub(source_start)
  } else {
    chunk_chars
  };
  let hi = hi.min(chunk_chars);
  let lo = lo.min(chunk_chars);
  (lo < hi).then_some((lo, hi))
}

impl AgentView {
  pub(super) fn is_compact_neighbor(entry: &ChatEntry) -> bool {
    matches!(
      entry,
      ChatEntry::Tool(_)
        | ChatEntry::AgentMessage(_)
        | ChatEntry::ShellCompletion(_)
        | ChatEntry::BashExecution(_)
    )
  }

  pub fn route_paste(&mut self, text: &str) -> bool {
    if let Some(hub) = self.model_hub.as_mut() {
      hub.paste(text);
      return true;
    }
    if let Some(selector) = self.scoped_models.as_mut() {
      selector.paste(text);
      return true;
    }
    if let Some(picker) = self.effort_picker.as_mut() {
      picker.paste(text);
      return true;
    }
    if let Some(picker) = self.workflow_size_picker.as_mut() {
      picker.paste(text);
      return true;
    }
    if let Some(mcp) = self.mcp_view.as_mut() {
      mcp.paste(text);
      return true;
    }
    if let Some(selector) = self.tree_selector.as_mut() {
      selector.paste(text);
      return true;
    }
    if let Some(auth) = self.provider_auth.as_mut() {
      auth.paste(text);
      return true;
    }
    if let Some(menu) = self.settings_menu.as_mut() {
      menu.paste(text);
      return true;
    }
    self.heartbeats_picker.is_some()
      || self.bash_view.is_some()
      || self.info_panel.is_some()
      || self.memory_tree.is_some()
      || self.fork_selector.is_some()
      || self.confirm.is_some()
      || self.reload_box.is_some()
      || self.auth_panel.is_some()
  }

  pub(crate) fn pane_mode(&self) -> crate::agents::worker_pane::PaneMode {
    if let Some(pane) = self.tty_pane.as_ref() {
      pane.mode
    } else {
      self
        .worker_pane
        .as_ref()
        .map_or(crate::agents::worker_pane::PaneMode::Hidden, |pane| {
          pane.mode
        })
    }
  }

  pub(crate) fn pane_rows(&mut self, width: usize, rows: usize) -> Vec<Line> {
    if self.tty_pane.is_some() {
      crate::terminal::tty_pane::pane_rows(self, width, rows)
    } else {
      crate::agents::worker_pane::pane_rows(self, width, rows)
    }
  }

  pub(crate) fn drain_tty(&mut self) -> bool {
    self
      .tty_pane
      .as_mut()
      .is_some_and(crate::terminal::tty_pane::TtyPane::drain)
  }

  #[must_use]
  pub fn new(theme: Theme) -> Self {
    Self {
      theme,
      code_block_indent: "  ".to_string(),
      editor: Editor::prompt(),
      chrome: ChromeState::default(),
      queued: crate::transcript::queued::QueuedMessages::default(),
      queue_selected: None,
      chat: Vec::new(),
      pending_bash: Vec::new(),
      detail: Detail::Overview,
      thinking_meta: std::collections::HashMap::new(),
      expanded_thinking: std::collections::HashSet::new(),
      thinking_cursor: 0,
      working: None,
      compaction: None,
      compaction_generation: 0,
      pulse_frame: 0,
      working_since: None,
      retry: None,
      quota_park: None,
      waiting_on: None,
      agents_panel: crate::agents::agents_panel::AgentsPanel::default(),
      pinned_agents: crate::agents::agents_panel::PinnedAgents::default(),
      stuck_after_secs: crate::agents::agents_panel::DEFAULT_STUCK_AFTER_SECS,
      model_hub: None,
      scoped_models: None,
      tree_selector: None,
      confirm: None,
      provider_auth: None,
      auth_panel: None,
      fork_selector: None,
      effort_picker: None,
      workflow_size_picker: None,
      mcp_view: None,
      factory_view: None,
      workflow_view: None,
      heartbeats_picker: None,
      bash_view: None,
      reload_box: None,
      side_pane: None,
      worker_pane: None,
      tty_pane: None,
      settings_menu: None,
      info_panel: None,
      memory_tree: None,
      show_images: true,
      previews: crate::terminal::terminal_image::Previews::default(),
      show_hardware_cursor: false,
      show_speed: true,
      splash_suppressed: false,
      quiet_startup: false,
      terminal_rows: 24,
      dock_cursor: None,
      ledger: ledger::Ledger::default(),
      scrollback: frame::Scrollback::Empty,
      fullscreen_shape: None,
      paces: std::collections::HashMap::new(),
      pace_rate: crate::status::pace::PaceRate::DEFAULT,
      loader_held_by_pace: None,
      md_caches: std::cell::RefCell::new(std::collections::HashMap::new()),
      toasts: crate::status::toast::Toasts::default(),
      screen_mode: crate::terminal::screen_mode::ScreenMode::Inline,
      layout: crate::status::studio::Layout::Terminal,
      viewport: viewport::Viewport::default(),
    }
  }

  pub fn terminal_rows(&self) -> u16 {
    self.terminal_rows
  }

  pub fn set_terminal_rows(&mut self, rows: u16) {
    self.terminal_rows = rows;
  }

  pub fn push_entry(&mut self, entry: ChatEntry) {
    self.chat.push(entry);
  }

  pub fn chat_len(&self) -> usize {
    self.chat.len()
  }

  pub fn pop_chat_entry(&mut self) -> Option<ChatEntry> {
    let index = self.chat.len().checked_sub(1)?;
    self.ledger.truncate(index);
    self.paces.remove(&index);
    self.viewport.forget_from(index);
    self.md_caches.borrow_mut().remove(&index);
    self.chat.pop()
  }

  pub fn update_status_row(
    &mut self,
    index: usize,
    text: &str,
    kind: crate::transcript::chat::StatusKind,
  ) -> bool {
    let Some(ChatEntry::Status {
      text: slot,
      kind: kind_slot,
    }) = self.chat.get_mut(index)
    else {
      return false;
    };
    *slot = text.to_string();
    *kind_slot = kind;
    self.mark_entry_stale(index);
    true
  }

  pub fn push(&mut self, item: TranscriptItem) {
    let mut entry = match item {
      TranscriptItem::UserMessage { text } => ChatEntry::User { text },
      TranscriptItem::SystemNote { text } => ChatEntry::Status {
        text,
        kind: crate::transcript::chat::StatusKind::Info,
      },
      TranscriptItem::Assistant {
        blocks,
        has_tool_calls,
      } => ChatEntry::Assistant(Box::new(crate::transcript::chat::AssistantMessage {
        blocks,
        has_tool_calls,
        streaming: false,
        error: None,
        aborted: false,
      })),
      TranscriptItem::ToolCall {
        id,
        name,
        arguments,
      } => ChatEntry::Tool(Box::new(crate::transcript::chat::ToolCallCard {
        id,
        name: crate::transcript::tool_card::ToolName::from(name),
        args: serde_json::from_str(&arguments).unwrap_or(serde_json::Value::Null),
        run: crate::transcript::tool_card::ToolRun::Queued,
      })),
      TranscriptItem::ToolResult {
        tool_call_id,
        tool_name,
        text,
        content,
        details,
        is_error,
      } => {
        let result = || crate::transcript::chat::ToolResultView {
          content: if content.is_empty() {
            vec![serde_json::json!({ "type": "text", "text": text })]
          } else {
            content
          },
          details: crate::transcript::tool_card::card_details(&tool_name, Some(&details)),
          is_error,
        };
        let pending = self.chat.iter_mut().enumerate().rev().find(|(_, entry)| {
                matches!(entry, ChatEntry::Tool(card) if card.id == tool_call_id && card.result().is_none())
            });
        if let Some((index, ChatEntry::Tool(card))) = pending {
          let now = std::time::Instant::now();
          let result_view = result();
          let taken = std::mem::take(&mut **card);
          **card = taken.start(now).apply_result(result_view, false, now);
          self.mark_entry_stale(index);
          return;
        }
        let view = result();
        ChatEntry::Tool(Box::new(crate::transcript::chat::ToolCallCard {
          id: tool_call_id,
          name: crate::transcript::tool_card::ToolName::from(tool_name),
          args: serde_json::Value::Null,
          run: crate::transcript::tool_card::ToolRun::Settled {
            started_at: None,
            ended_at: std::time::Instant::now(),
            result: view,
          },
        }))
      }
      TranscriptItem::BashExecution {
        command,
        output,
        exit_code,
        cancelled,
        omitted,
        artifact,
        excluded,
      } => {
        let card =
          crate::transcript::bash_card::BashExecutionCard::new_running("", &command, excluded)
            .append_output(&output)
            .complete(exit_code, cancelled, omitted, artifact);
        ChatEntry::BashExecution(Box::new(card))
      }
      TranscriptItem::ModelChange { provider, model_id } => ChatEntry::Status {
        text: format!("Model: {provider}/{model_id}"),
        kind: crate::transcript::chat::StatusKind::Info,
      },
      TranscriptItem::CustomRow { entry } => entry,
    };
    if let ChatEntry::BashExecution(card) = &mut entry {
      card.suppress_leading_space = matches!(self.chat.last(), Some(ChatEntry::AgentMessage(_)));
    }
    self.push_entry(entry);
  }

  pub fn clear_chat(&mut self, why: frame::TranscriptBreak) {
    self.reset_chat(why, &[]);
    self.chat.clear();
  }

  pub(crate) fn replace_chat(&mut self, why: frame::TranscriptBreak, entries: Vec<ChatEntry>) {
    self.reset_chat(why, &entries);
    self.chat = entries;
  }

  fn reset_chat(&mut self, why: frame::TranscriptBreak, entries: &[ChatEntry]) {
    let committed = self.ledger.committed();
    let shared = match why {
      TranscriptBreak::Session | TranscriptBreak::Branch => 0,
      TranscriptBreak::Resync | TranscriptBreak::Rebuild => self
        .chat
        .iter()
        .zip(entries)
        .take(committed)
        .take_while(|(old, new)| same_committed_entry(old, new))
        .count(),
    };
    let replaced = match self.scrollback {
      frame::Scrollback::Replaced(_) => true,
      frame::Scrollback::Empty | frame::Scrollback::Written => committed > shared,
    };
    if replaced {
      self.scrollback = frame::Scrollback::Replaced(why);
    }
    self.ledger.truncate(shared);
    self.paces.clear();
    self.viewport.replace(why);
    self.md_caches.borrow_mut().clear();
    self.previews.clear();
    self.pending_bash.clear();
  }

  pub fn mark_entry_stale(&mut self, index: usize) {
    self.viewport.forget(index);
  }

  pub fn note_resize(&mut self) {
    self.viewport.stale = true;
  }

  #[must_use]
  pub fn is_pacing(&self) -> bool {
    self.paces.values().any(|pace| !pace.drained())
  }

  pub fn start_loader(&mut self, working: WorkingState, since: std::time::Instant) {
    self.working = Some(working);
    self.working_since = Some(since);
    self.loader_held_by_pace = None;
  }

  pub fn stop_loader(&mut self) {
    if let Some(working) = self.working.take() {
      self.loader_held_by_pace = self.is_pacing().then_some(working);
    }
    self.working_since = None;
  }

  pub(crate) fn loader_row(&self) -> Option<&WorkingState> {
    self.working.as_ref().or(self.loader_held_by_pace.as_ref())
  }

  pub(crate) fn cycle_detail(&mut self) {
    self.detail = self.detail.next();
  }
}

fn same_committed_entry(old: &ChatEntry, new: &ChatEntry) -> bool {
  use crate::transcript::tool_card::ToolRun;
  if let (ChatEntry::Tool(a), ChatEntry::Tool(b)) = (old, new) {
    return a.id == b.id
      && a.name == b.name
      && a.args == b.args
      && matches!(
        (&a.run, &b.run),
        (ToolRun::Settled { result: left, .. }, ToolRun::Settled { result: right, .. })
          | (ToolRun::Aborted { result: left, .. }, ToolRun::Aborted { result: right, .. })
          if left == right
      );
  }
  old == new
}

#[cfg(test)]
mod chunk_selection_tests;
#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod tests;
