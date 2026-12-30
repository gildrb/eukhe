use eukhe_types::daemon::{MemoryTreeReply, MemoryUpdate, MemoryZoom, MEMORY_TREE_CAPABILITY};

use super::chat_view::fetch;
use super::{AgentView, DaemonCommand, Map, SessionUi};
use crate::panels::memory_tree::{MemoryTreeAction, MemoryTreeFetch, MemoryTreeView};
use crate::transcript::memory_block::MemoryGauge;

pub(crate) struct MemoryTreeUpdate {
  pub epoch: u64,
  pub fetch: MemoryTreeFetch,
}

impl SessionUi {
  pub(super) fn handle_memory_command(&mut self, args: &str, text: &str, view: &mut AgentView) {
    if !args.trim().is_empty() {
      view.editor.set_text(text);
      self.error_row("Usage: /memory [view|model]", view);
      return;
    }
    if !self
      .client
      .supports_server_capability(MEMORY_TREE_CAPABILITY)
    {
      self.error_row(
        "this daemon does not serve the memory tree; restart it to update",
        view,
      );
      return;
    }
    self.memory_tree_epoch += 1;
    view.memory_tree = Some(MemoryTreeView::new());
    self.spawn_memory_tree_fetch(/*node*/ None);
    self.dirty = true;
  }

  fn spawn_memory_tree_fetch(&self, node: Option<MemoryZoom>) {
    let epoch = self.memory_tree_epoch;
    let updates = self.memory_tree_updates.clone();
    let client = self.client.clone();
    let request = DaemonCommand::GetMemoryTree {
      id: None,
      active_session_id: self.active_session_id.clone(),
      node,
      rest: Map::default(),
    };
    tokio::spawn(async move {
      let reply = fetch::<MemoryTreeReply>(&client, request, "get_memory_tree")
        .await
        .map(|reply| reply.tree);
      let _ = updates.send(MemoryTreeUpdate {
        epoch,
        fetch: MemoryTreeFetch { node, reply },
      });
    });
  }

  pub(crate) fn apply_memory_tree_update(
    &mut self,
    update: MemoryTreeUpdate,
    view: &mut AgentView,
  ) {
    if update.epoch != self.memory_tree_epoch {
      return;
    }
    if let Some(tree) = view.memory_tree.as_mut() {
      tree.apply(update.fetch);
      self.dirty = true;
    }
  }

  pub(super) fn apply_memory_tree_action(
    &mut self,
    action: MemoryTreeAction,
    view: &mut AgentView,
  ) {
    match action {
      MemoryTreeAction::None => {}
      MemoryTreeAction::Close => {
        view.memory_tree = None;
        self.memory_tree_epoch += 1;
      }
      MemoryTreeAction::Fetch(node) => self.spawn_memory_tree_fetch(Some(node)),
    }
    self.dirty = true;
  }

  pub(super) fn apply_memory_update(&mut self, update: &MemoryUpdate, view: &mut AgentView) {
    let before = self.memory.unwrap_or_else(|| MemoryGauge::seeded(0));
    self.set_memory_gauge(before.after(update), view);
  }

  pub(super) fn set_memory_gauge(&mut self, gauge: MemoryGauge, view: &mut AgentView) {
    self.memory = Some(gauge);
    view.chrome.memory = Some(gauge);
    self.dirty = true;
  }

  pub(super) fn settle_memory_gauge(&mut self, view: &mut AgentView) {
    if let Some(mut gauge) = self.memory {
      gauge.settle();
      self.set_memory_gauge(gauge, view);
    }
  }
}
