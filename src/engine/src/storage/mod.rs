mod discovery;
pub(crate) mod document_updates;
pub(crate) mod entries;
mod export;
pub mod export_html;
mod fork;
pub mod history;
pub(crate) mod import;
pub(crate) mod main_conversation;
pub(crate) mod recovery;
mod staging;
pub mod undo;
pub mod workspace_snapshot;

#[derive(Clone, Copy)]
pub(crate) enum Checkpoint {
  Default,
  Always,
  Never,
}

pub(crate) const fn v1_doc<T: Default>(
  kind: &'static str,
  fork: eukhe_durable::types::LatestFork,
  checkpoint: Checkpoint,
) -> eukhe_durable::documents::ConversationDoc<T> {
  use eukhe_durable::documents::{ConversationDoc, DocDefinition};

  let definition = DocDefinition {
    kind,
    version: 1,
    initial: T::default,
    migrate: None,
    checkpoint_when: match checkpoint {
      Checkpoint::Default => None,
      Checkpoint::Always => Some(|_, _, _| true),
      Checkpoint::Never => Some(|_, _, _| false),
    },
  };

  if let Ok(token) = ConversationDoc::define(definition, fork) {
    token
  } else {
    panic!("version one is a valid document version")
  }
}

pub(crate) async fn append_recorded_entry(
  conversation: &eukhe_durable::harness::Conversation,
  outcomes_doc: &'static eukhe_durable::documents::ConversationDoc<OutcomesState>,
  key: String,
  entry: eukhe_durable::types::EntryDraft,
  cx: &eukhe_chord::context::Context,
) -> anyhow::Result<()> {
  use std::collections::HashMap;

  use eukhe_durable::session::SessionError;

  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move {
        let draft = tx.doc(outcomes_doc, conversation_id).await?;
        let mut recorded: HashMap<String, bool> = if let Some(item) = draft.get("recorded")? {
          eukhe_chord::json::from_json(&item.to_value()?)?
        } else {
          HashMap::new()
        };
        if recorded.contains_key(key.as_str()) {
          return Ok(());
        }
        recorded.insert(key, true);
        draft.set(
          "recorded",
          eukhe_chord::json::to_json(&recorded).map_err(SessionError::other)?,
        )?;
        tx.append_entry(conversation_id, entry).await?;
        Ok(())
      },
      cx,
    )
    .await?;
  Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OutcomesState {
  pub recorded: std::collections::HashMap<String, bool>,
}

pub use discovery::{
  list_sessions, most_recent_session_for_cwd, read_main_transcript, read_session_cwd,
  read_session_document, resolve_session, session_candidates, DiscoveryError, MainTranscript,
  ResolvedListing, SessionListing, SessionLocation,
};
pub use entries::{
  bash_entry_draft, bash_entry_text, custom_entry_content, custom_entry_draft, hidden_input,
  input_entry, is_display_only_custom_type, is_input_entry, BashEntryData, BranchSummaryData,
  CustomEntryData, CustomStateData, HiddenInput, BASH_ENTRY, BRANCH_SUMMARY_ENTRY,
  COMPACTION_SUMMARY_ENTRY, CUSTOM_ENTRY, CUSTOM_STATE_ENTRY,
};
pub(crate) use export::read_export_data;
pub use export::{export_header, export_rows, ExportRows};
pub use fork::{
  fork_main_conversation, fork_session, fork_session_conversation, ForkError, ForkPoint,
  ForkedSession,
};
pub use import::{import_legacy_session, ImportError, ImportReport};
pub use main_conversation::{
  main_conversation, main_conversation_id, set_main_conversation, SessionState, SESSION_DOC,
};
pub use recovery::{can_import, RecoveredSession};
pub use staging::{sweep_stale_staging_dirs, StagingSweep};
