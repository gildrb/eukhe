#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// - the render routes are flat tables (one arm per route); splitting them
//   would add indirection without changing the flow.
#![allow(clippy::too_many_lines)]
// - widget state structs carry independent flag bits; a nested struct
//   would add indirection without changing the shape.
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
// - the futures are bounded by the surface's lifetime; boxing them would
//   add an allocation to the steady-state loop.
#![allow(clippy::large_futures)]
// - the wrappers preserve a uniform Result-returning API surface; unwrap
//   removals would ripple through the callers without changing behavior.
#![allow(clippy::unnecessary_wraps)]

mod agents;
mod input;
mod interaction;
mod panels;
mod preferences;
mod render;
mod status;
mod terminal;
#[cfg(test)]
mod testing;
mod transcript;

pub use agents::{
  agents_panel, agents_view, agents_view_forest, agents_view_search, agents_view_state, subagents,
  swarm_block, worker_pane,
};
pub use input::{
  autocomplete, bash_bang, command_paths, dictation, editor, fuzzy, hotkeys, image_load,
  keybindings, keys, path_argument, prompt_stash,
};
pub use interaction::{app, daemon_reconnect, interactive, session_open_error, session_ui};
pub use panels::{
  auth_panel, bash_view, config_selector, confirm, effort_picker, factory_view, heartbeats_picker,
  info_commands, info_panel, mcp_view, memory_tree, model_hub, model_picker, scoped_models,
  settings_menu, tree_display, tree_list, tree_nodes, tree_selector, user_message_selector,
  workflow_size_picker, workflow_view,
};
pub use preferences::{client_auth, client_settings, provider_auth, theme, theme_catalog};
pub use render::{
  ansi, code_preview, glyphs, hyperlinks, markdown, markdown_table, rows, style, view, width,
};
pub use status::{
  activity, budget_text, chrome, gen_speed, git_placement, incident_notices, loop_surface, pace,
  status_line, studio, toast, turn_usage,
};
pub use terminal::{exit_guard, osc133, osc52, screen_mode, tty_pane};
pub use transcript::{
  bash_card, chat, chat_slash, custom_message, error_summary, memory_block, print_trace, queued,
  session, side_question, snapshot, tool_card,
};

use render::style::Style;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
  pub style: Style,
  pub content: String,
}

impl Span {
  pub fn raw(content: impl Into<String>) -> Self {
    Span {
      style: Style::default(),
      content: content.into(),
    }
  }

  pub fn styled(content: impl Into<String>, style: Style) -> Self {
    Span {
      style,
      content: content.into(),
    }
  }
}

pub type Line = Vec<Span>;
