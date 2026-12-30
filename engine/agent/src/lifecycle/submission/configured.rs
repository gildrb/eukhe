use eukhe_chord::context::Context;
use eukhe_durable::errors::ConversationBusy;
use eukhe_durable::harness::types::WhenBusy;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::TaskOutcome;
use eukhe_types::pi_ai::UserContent;

use super::Future;
use crate::lifecycle::{
  classify_prompt_command, execute_removed_command, execute_session_command, EukheSession,
  PromptCommand, SessionCommandError,
};

#[derive(Debug, thiserror::Error)]
pub enum ConfiguredPromptError {
  #[error(transparent)]
  Busy(SessionError),
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Command(#[from] SessionCommandError),
  #[error("{0}")]
  CompactionFailed(String),
  #[error("{}", .0.as_deref().unwrap_or("Compaction cancelled"))]
  CompactionAborted(Option<String>),
  #[error("{0}")]
  CompactionOrphaned(String),
}

impl ConfiguredPromptError {
  #[must_use]
  pub fn admission(error: SessionError) -> Self {
    if matches!(&error, SessionError::Other(inner) if inner.is::<ConversationBusy>()) {
      Self::Busy(error)
    } else {
      Self::Session(error)
    }
  }
}

impl EukheSession {
  /// # Errors
  pub fn submit_configured<'a, G: Send + 'a>(
    &'a self,
    message: &str,
    content: impl FnOnce() -> UserContent + Send + 'a,
    behavior: Option<WhenBusy>,
    command_access: impl Future<Output = G> + Send + 'a,
    cx: &'a Context,
  ) -> impl Future<Output = Result<(), ConfiguredPromptError>> + Send + 'a {
    let command = classify_prompt_command(message);
    async move {
      let Some(command) = command else {
        return self
          .acknowledge_prompt(content(), behavior.unwrap_or(WhenBusy::Reject), cx)
          .await
          .map_err(ConfiguredPromptError::admission);
      };
      let main = self.main();
      let outcome = {
        let _access = command_access.await;
        match command {
          PromptCommand::Session(command) => {
            execute_session_command(self, &main, &command, cx).await
          }
          PromptCommand::Removed(command) => {
            execute_removed_command(&main, &command, cx).await?;
            return Ok(());
          }
        }
      };
      if let Some(error) = outcome.error {
        return Err(error.into());
      }
      if let Some(task) = outcome.compaction {
        let settled = self.harness().wait_for_task(task, cx).await?;
        match settled.outcome {
          TaskOutcome::Completed { .. } => {}
          TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error } => {
            return Err(ConfiguredPromptError::CompactionFailed(error.message));
          }
          TaskOutcome::Aborted { reason, .. } => {
            return Err(ConfiguredPromptError::CompactionAborted(reason));
          }
          TaskOutcome::Orphaned { reason } => {
            return Err(ConfiguredPromptError::CompactionOrphaned(reason));
          }
        }
      }
      Ok(())
    }
  }
}
