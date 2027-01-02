use std::path::Path;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::documents::{DocDefinition, SessionDoc};
use eukhe_durable::harness::json::assign_json;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{Session, SessionError, SessionResult};
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_durable::types::DocumentReaderExt;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionMeta {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) name: Option<String>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) anthropic_warning_shown: bool,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) archived: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) parent_session_path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) parent_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) parent_active_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) rlm_depth: Option<u32>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) worker: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lineage {
  pub(crate) parent_session_path: String,
  pub(crate) parent_session_id: Option<String>,
  pub(crate) parent_active_session_id: Option<String>,
  pub(crate) rlm_depth: u32,
  pub(crate) worker: bool,
}

/// The session-scope `eukhe.daemon.session` document (version 1).
pub(crate) static SESSION_META_DOC: SessionDoc<SessionMeta> = if let Ok(token) =
  SessionDoc::define(DocDefinition {
    kind: "eukhe.daemon.session",
    version: 1,
    initial: SessionMeta::default,
    migrate: None,
    checkpoint_when: None,
  }) {
  token
} else {
  panic!("eukhe.daemon.session has a valid version")
};

/// # Errors
pub(crate) async fn read_session_meta(
  harness: &Harness,
  cx: &Context,
) -> SessionResult<SessionMeta> {
  if let Some(value) = harness.snapshot(&SESSION_META_DOC, (), cx).await? {
    from_json(&JsonValue::Object(value)).map_err(SessionError::other)
  } else {
    Ok(SessionMeta::default())
  }
}

/// # Errors
pub(crate) async fn set_session_name(
  harness: &Harness,
  name: Option<String>,
  cx: &Context,
) -> SessionResult<()> {
  let value = if let Some(name) = name {
    to_json(&name).map_err(SessionError::other)?
  } else {
    JsonValue::Null
  };
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        if value.is_null() {
          if draft.get("name")?.is_some() {
            draft.delete("name")?;
          }
        } else {
          assign_json(&draft, "name", &value)?;
        }
        Ok(())
      },
      cx,
    )
    .await
}

/// # Errors
pub(crate) async fn mark_anthropic_warning_shown(
  harness: &Harness,
  cx: &Context,
) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        assign_json(&draft, "anthropicWarningShown", &JsonValue::Bool(true))?;
        Ok(())
      },
      cx,
    )
    .await
}

/// # Errors
pub(crate) async fn record_lineage(
  harness: &Harness,
  lineage: Lineage,
  cx: &Context,
) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        assign_json(
          &draft,
          "parentSessionPath",
          &JsonValue::String(lineage.parent_session_path.into()),
        )?;
        if let Some(parent) = lineage.parent_session_id {
          assign_json(&draft, "parentSessionId", &JsonValue::String(parent.into()))?;
        }
        if let Some(parent) = lineage.parent_active_session_id {
          assign_json(
            &draft,
            "parentActiveSessionId",
            &JsonValue::String(parent.into()),
          )?;
        }
        assign_json(&draft, "rlmDepth", &JsonValue::from(lineage.rlm_depth))?;
        assign_json(&draft, "worker", &JsonValue::Bool(lineage.worker))?;
        Ok(())
      },
      cx,
    )
    .await
}

/// # Errors
pub(crate) async fn mark_archived(harness: &Harness, cx: &Context) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        assign_json(&draft, "archived", &JsonValue::Bool(true))?;
        Ok(())
      },
      cx,
    )
    .await
}

/// # Errors
pub(crate) async fn clear_archived(harness: &Harness, cx: &Context) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        draft.delete("archived")?;
        Ok(())
      },
      cx,
    )
    .await
}

pub(crate) enum OfflineMetaChange<'a> {
  Archive,
  Rename(&'a str),
}

/// # Errors
pub(crate) async fn commit_offline_meta(
  dir: &Path,
  change: OfflineMetaChange<'_>,
  cx: &Context,
) -> anyhow::Result<()> {
  let Some(directory) = dir.to_str() else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "session storage path {} is not UTF-8",
      dir.display()
    )));
  };
  let storage = open_native_jsonl_storage(
    directory,
    cx,
    JsonlStorageOptions {
      fsync: true,
      ..JsonlStorageOptions::default()
    },
  )
  .await?;
  let session = Session::new(Arc::new(storage));
  let (key, value) = match change {
    OfflineMetaChange::Archive => ("archived", JsonValue::Bool(true)),
    OfflineMetaChange::Rename(name) => ("name", to_json(&name).map_err(SessionError::other)?),
  };
  let committed = session
    .commit(
      move |tx| async move {
        let draft = tx.doc(&SESSION_META_DOC, ()).await?;
        assign_json(&draft, key, &value)?;
        Ok(())
      },
      cx,
    )
    .await;
  let closed = session.close(cx).await;
  committed?;
  closed?;
  Ok(())
}
