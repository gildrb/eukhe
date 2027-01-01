use std::future::Future;

use anyhow::Result;

use super::{AgentView, AuthSelectorKind, SessionUi, TreeSelector, UserMessageSelector};
use crate::panels::mcp_view::McpView;
use crate::preferences::provider_auth::ProviderRow;

pub(crate) enum MenuUpdate {
  Tree(Option<Box<TreeSelector>>),
  Fork(UserMessageSelector),
  Mcp(Box<McpView>),
  Providers(AuthSelectorKind, Vec<ProviderRow>),
  ScopedModels(Result<serde_json::Value>),
  Effort(Result<serde_json::Value>),
}

impl SessionUi {
  pub(super) fn cancel_menu_load(&mut self) {
    self.menu_load = tokio::task::JoinSet::new();
  }

  pub(super) fn load_menu(
    &mut self,
    load: impl Future<Output = Result<MenuUpdate>> + Send + 'static,
  ) {
    self.cancel_menu_load();
    self.menu_load.spawn(load);
    self.dirty = true;
  }

  pub(crate) async fn next_menu_update(&mut self) -> Option<Result<MenuUpdate>> {
    self.menu_load.join_next().await.map(|result| {
      result
        .map_err(anyhow::Error::from)
        .and_then(std::convert::identity)
    })
  }

  pub(crate) fn apply_menu_update(&mut self, update: Result<MenuUpdate>, view: &mut AgentView) {
    match update {
      Ok(MenuUpdate::Tree(loaded)) => {
        if let Some(tree) = &mut view.tree_selector {
          if let Some(ready) = loaded {
            tree.finish_loading(*ready);
          } else {
            view.tree_selector = None;
            self.note("No entries in session", view);
          }
        }
      }
      Ok(MenuUpdate::Fork(loaded)) => {
        if let Some(selector) = &mut view.fork_selector {
          if loaded.is_empty() {
            view.fork_selector = None;
            self.note("No messages to fork from", view);
          } else {
            *selector = loaded;
          }
        }
      }
      Ok(MenuUpdate::Mcp(loaded)) => {
        if let Some(panel) = &mut view.mcp_view {
          panel.finish_loading(*loaded);
        }
      }
      Ok(MenuUpdate::ScopedModels(result)) => self.finish_scoped_models(result, view),
      Ok(MenuUpdate::Effort(result)) => self.finish_effort(result, view),
      Ok(MenuUpdate::Providers(kind, rows)) => {
        if let Some(panel) = &mut view.provider_auth {
          if kind == AuthSelectorKind::Logout && rows.is_empty() {
            view.provider_auth = None;
            self.note("No stored credentials to remove. /logout only removes credentials saved by /login; environment variables and models.json config are unchanged.", view);
          } else {
            panel.finish_loading(rows);
          }
        }
      }
      Err(error) => {
        view.tree_selector = None;
        view.fork_selector = None;
        view.mcp_view = None;
        view.provider_auth = None;
        view.effort_picker = None;
        self.picker_restored_draft = false;
        self.error_row(&format!("{error:#}"), view);
      }
    }
    self.dirty = true;
  }
}
