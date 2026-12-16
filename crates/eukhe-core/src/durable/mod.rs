//! The eukhe agent on the durable Harness (`eukhe-durable`): session open,
//! model collection, settings source, execution environments, and the eukhe
//! extensions (`eukhe.prompt`, `eukhe.rlm`, `eukhe.optchat`, `eukhe.autonomous`,
//! `eukhe.children`). Each extension module exposes
//! `extension(deps: &Arc<HostDeps>) -> Arc<Extension>`; `registry` installs
//! them in order.

pub mod acceptance;
mod admission_gate;
pub mod autonomous;
pub mod bounded_output;
pub mod branch_summary;
pub mod budget;
pub mod children;
pub(crate) mod claims;
mod codemode;
pub mod compaction;
mod computer;
pub mod cvar_agent;
mod deps;
pub mod directors;
mod discovery;
mod document_updates;
pub mod documents;
pub(crate) mod editor_permission;
mod entries;
mod env;
mod export;
mod fork;
mod import;
pub mod jobs;
pub mod loop_mode;
mod main_conversation;
pub mod messages;
mod models;
pub mod observe;
mod open;
pub mod optchat;
pub(crate) mod path_policy;
pub mod pending;
mod prompt;
pub mod ran_effects;
mod registry;
mod retry_outcome;
pub mod rlm;
mod runner;
mod service_task;
pub(crate) mod session_commands;
mod settings;
pub(crate) mod shell;
mod skill_expand;
mod staging;
mod state_tree;
mod stream_rules;
mod tool_contract;
pub mod tool_surface;
pub mod workflow;

/// Checkpoint policy for a version-one conversation document.
#[derive(Clone, Copy)]
enum Checkpoint {
    Default,
    Always,
    Never,
}

/// Version one has no earlier version to migrate; the store default is
/// distinct from explicitly never checkpointing.
const fn v1_doc<T: Default>(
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

    match ConversationDoc::define(definition, fork) {
        Ok(token) => token,
        Err(_) => panic!("version one is a valid document version"),
    }
}

/// Record `key` and append its entry in one conversation commit.
///
/// Replayed observations do not append another entry.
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
                let mut recorded: HashMap<String, bool> = match draft.get("recorded")? {
                    Some(item) => eukhe_chord::json::from_json(&item.to_value()?)?,
                    None => HashMap::new(),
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

/// Recorded task or entry ids whose outcome row has already been appended.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OutcomesState {
    /// The ids already recorded.
    pub recorded: std::collections::HashMap<String, bool>,
}

pub use admission_gate::AdmissionStateSink;
pub use computer::DesktopPort;
pub use deps::{
    EditorPermissionSink, HarnessCell, HostCall, HostCallHandler, HostDeps, HostRequestRegistry,
    JobSettledSink, LateAgentMessageSink, ModelRequest, OpenedSession, ParentLink, PromptConfig,
    ServiceStart, ServiceStop, SessionConfig, SessionHost, SessionRole, SessionShape,
    SessionStorage, StoredWork, SummaryDeltaSink,
};
pub use discovery::{
    list_sessions, most_recent_session_for_cwd, read_main_transcript, read_session_cwd,
    read_session_document, resolve_session, DiscoveryError, MainTranscript, ResolvedListing,
    SessionListing, SessionLocation,
};
pub use entries::{
    bash_entry_draft, bash_entry_text, custom_entry_content, custom_entry_draft, hidden_input,
    input_entry, is_display_only_custom_type, is_input_entry, BashEntryData, BranchSummaryData,
    CustomEntryData, CustomStateData, HiddenInput, BASH_ENTRY, BRANCH_SUMMARY_ENTRY,
    COMPACTION_SUMMARY_ENTRY, CUSTOM_ENTRY, CUSTOM_STATE_ENTRY,
};
pub use env::env_factory;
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
pub use models::accounts::AccountBook;
pub use models::fallback;
pub use models::provider::{AccountSwitch, ModelMove, ProviderRuntime, ProviderWireEvent};
pub use models::{
    compose_models_json, create_models, join_refreshed_models, resolve_session_model, ModelsError,
    ResolvedModel, SavedSetting, SessionModels, Substitution, ThinkingRequest,
    DEFAULT_MODEL_NOTICE_CUSTOM_TYPE, MODEL_BACKUP_SWITCH_CUSTOM_TYPE,
};
pub use open::{open_session, session_artifact_dir_for_log, EukheSession, OpenError};
pub use prompt::{CLOSING_KEYS, PROMPT_EXTENSION, SECTION_KEYS, SHARED_SECTIONS};
pub use registry::create_eukhe_registry;
pub use session_commands::{
    classify_session_command, commit_session_command_echo, commit_session_command_failure,
    execute_session_command, SessionCommand, SessionCommandError, SessionCommandName,
    SessionCommandOutcome,
};
pub use settings::{
    carried_thinking_level, default_thinking_level, harness_settings, EukheSettings,
};
pub use staging::{sweep_stale_staging_dirs, StagingSweep};
pub use state_tree::{LiveStateTree, TreeCursor};
