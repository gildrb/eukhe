use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use eukhe_ai::utils::text::get_system_message_text;
use eukhe_ai::utils::transcript::{get_current_system_message, get_current_tools};
use eukhe_chord::context::Context;
use eukhe_core::storage::history::manager::format_iso_now;
use eukhe_core::{
  session::HostDeps,
  storage::{export_header, export_rows, ExportRows},
};
use eukhe_durable::harness::Conversation;
use eukhe_durable::types::EntryRecord;
use serde_json::{json, Value};

const PAGE: usize = 1_000;

async fn history(conversation: &Conversation, cx: &Context) -> Result<Vec<EntryRecord>> {
  conversation
    .history(PAGE, cx)
    .await
    .context("reading the conversation history")
}

fn header(deps: &HostDeps) -> Value {
  export_header(&deps.session_id, &deps.cwd.to_string_lossy())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExportThemes {
  Client(Vec<PathBuf>),
  Session,
}

impl ExportThemes {
  pub(crate) fn from_payload(payload: &Value) -> Self {
    if let Some(paths) = payload.get("themePaths").and_then(Value::as_array) {
      ExportThemes::Client(
        paths
          .iter()
          .filter_map(Value::as_str)
          .map(PathBuf::from)
          .collect(),
      )
    } else {
      ExportThemes::Session
    }
  }
}

/// # Errors
pub(crate) async fn export_html(
  deps: &HostDeps,
  conversation: &Conversation,
  output_path: Option<&str>,
  themes: ExportThemes,
  cx: &Context,
) -> Result<String> {
  let ExportRows { entries, leaf_id } = export_rows(&history(conversation, cx).await?)?;
  let view = conversation
    .context(cx, eukhe_durable::harness::types::ContextOptions::default())
    .await
    .context("reading the conversation context")?;
  let system_prompt =
    get_current_system_message(&view.messages).map(|message| get_system_message_text(&message));
  let tools = get_current_tools(&view.messages)
    .iter()
    .map(|tool| {
      json!({
          "name": tool.name,
          "description": tool.description,
          "parameters": tool.parameters,
      })
    })
    .collect();
  let data = eukhe_core::storage::export_html::SessionExportData {
    header: header(deps),
    entries,
    leaf_id,
    system_prompt,
    tools: Some(tools),
  };
  let sources = match themes {
    ExportThemes::Client(registered) => eukhe_theme::ThemeSources {
      registered,
      custom_dir: Some(deps.agent_dir.join("themes")),
      diagnostics: Vec::new(),
    },
    ExportThemes::Session => {
      eukhe_core::resources::theme_sources(&eukhe_core::resources::ThemePathOptions {
        cwd: deps.cwd.clone(),
        agent_dir: deps.agent_dir.clone(),
        additional_theme_paths: Vec::new(),
        no_themes: false,
      })
    }
  };
  let resolved = sources.resolve(
    &deps.settings.manager().get_theme().unwrap_or_default(),
    eukhe_core::resources::theme_rules::THEME_RULES,
  );
  for warning in &resolved.warnings {
    tracing::warn!(%warning, "export theme");
  }
  eukhe_core::storage::export_html::export_session_to_html(
    &data,
    &resolved.palette,
    Path::new(&format!("{}.jsonl", deps.session_id)),
    output_path,
  )
}

/// # Errors
pub(crate) async fn export_jsonl(
  deps: &HostDeps,
  conversation: &Conversation,
  output_path: Option<&str>,
  cx: &Context,
) -> Result<String> {
  let rows = export_rows(&history(conversation, cx).await?)?.entries;
  let file_path = match output_path {
    Some(path) if Path::new(path).is_absolute() => PathBuf::from(path),
    Some(path) => deps.cwd.join(path),
    None => deps.cwd.join(format!(
      "session-{}.jsonl",
      format_iso_now().replace([':', '.'], "-")
    )),
  };
  if let Some(parent) = file_path.parent() {
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
  }
  let mut lines = vec![serde_json::to_string(&header(deps))?];
  for row in &rows {
    lines.push(serde_json::to_string(row)?);
  }
  std::fs::write(&file_path, format!("{}\n", lines.join("\n")))
    .with_context(|| format!("writing {}", file_path.display()))?;
  Ok(file_path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests;
