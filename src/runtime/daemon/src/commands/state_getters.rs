use std::sync::Arc;

use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::transcript::get_current_system_message;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::providers::models::ModelRegistry;
use eukhe_durable::harness::compaction::context_tokens;
use eukhe_durable::harness::types::{ContextOptions, ContextView, PromptInput};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::EntryRecord;
use eukhe_tokens::Tokenizer;
use eukhe_types::daemon::{
  ChatViewSnapshot, MemoryReply, MemorySnapshot, MemoryStatusSnapshot, MemoryTree, MemoryTreeReply,
  MemoryZoom,
};
use eukhe_types::pi_ai::{IndexMap, Model};
use serde_json::{json, Value};

use crate::worker::durable_host::wire_messages::{
  assistant_context_tokens, entry_wire_message_with, transcript_messages_of, transcript_rows,
};
use crate::worker::{lock_core, model_identity, shown_model, CommandResult, HostedSession, Worker};
use crate::workspace::context_tree_cache::WalkRequest;

impl Worker {
  pub(crate) fn handle_get_connection_state(&self) -> CommandResult {
    self.ready()?;
    let state = self.connection_state();
    let mut value = serde_json::to_value(&state).unwrap_or(Value::Null);
    value["heartbeat"] = Value::Null;
    Ok(Some(value))
  }

  pub(crate) async fn handle_get_context_tree(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let (label, ledger, identity, catalog, session_id, parent_id) = {
      let core = lock_core(&self.core);
      let catalog = shown_model(&core, &self.session);
      (
        core
          .session_name
          .clone()
          .unwrap_or_else(|| "main agent".to_string()),
        core
          .view
          .as_ref()
          .map_or_default(|view| view.translator.mirror().usage.clone()),
        model_identity(&core, catalog.as_ref()),
        catalog,
        (!core.session_id.is_empty()).then(|| core.session_id.clone()),
        core.rlm_child_id.clone(),
      )
    };
    let meter = catalog.as_ref().and_then(ContextMeter::of_model);
    let main = hosted.main()?;
    let context_usage = match meter {
      Some(meter) => {
        let view = main
          .context(&BACKGROUND_CONTEXT, ContextOptions::default())
          .await?;
        Some(context_usage(&view, &meter))
      }
      None => None,
    };
    let snapshots = crate::rlm_surface::rlm_child_snapshots(&hosted, parent_id.as_deref())
      .await
      .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let children = self
      .context_tree
      .serve_children(session_id.as_deref(), &snapshots);
    self.poke_context_tree_refresh();
    let (own_usage, own_usage_by_model) = ledger_usage(&ledger);
    let total_usage = usage::tree_total(&own_usage, &children);
    let mut tree = json!({
        "id": "root",
        "label": label,
        "status": "active",
        "ownUsage": own_usage,
        "totalUsage": total_usage,
        "children": children,
    });
    if let Some(model) = identity {
      tree["model"] = model;
    }
    if let Some(usage) = context_usage {
      tree["contextUsage"] = usage;
    }
    if let Some(by_model) = own_usage_by_model {
      tree["ownUsageByModel"] = Value::Array(by_model);
    }
    Ok(Some(tree))
  }

  pub(crate) fn poke_context_tree_refresh(&self) {
    let request = self.session.get().and_then(|hosted| {
      let core = lock_core(&self.core);
      (!core.session_id.is_empty()).then(|| WalkRequest {
        session_id: core.session_id.clone(),
        session_file: core.session_file().map(std::path::PathBuf::from),
        hosted: std::sync::Arc::downgrade(&hosted),
        parent_id: core.rlm_child_id.clone(),
      })
    });
    self
      .context_tree
      .poke_refresh(&self.config.agent_dir, request);
  }

  pub(crate) fn handle_get_commands(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let commands = resources::connection_commands(&hosted.deps().resources);
    Ok(Some(json!({ "commands": commands })))
  }

  pub(crate) fn handle_get_resource_snapshot(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let deps = hosted.deps();
    let snapshot = resources::resource_snapshot(&deps.resources, hosted.session_id(), &deps.cwd);
    Ok(Some(snapshot))
  }

  pub(crate) async fn handle_get_session_context(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let main = hosted.main()?;
    let cx = &BACKGROUND_CONTEXT;
    let messages = {
      let view = main.context(cx, ContextOptions::default()).await?;
      transcript_messages_of(view.entries.iter().map(AsRef::as_ref))
    };
    let agent = main.agent(cx).await?;
    let service_tier = lock_core(&self.core).service_tier;
    Ok(Some(json!({
        "context": {
            "messages": messages,
            "thinkingLevel": agent.thinking_level.as_str(),
            "serviceTier": service_tier,
            "model": agent.model.map(|model| json!({
                "provider": model.provider,
                "modelId": model.model_id,
            })),
        }
    })))
  }

  pub(crate) async fn handle_get_system_prompt(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let prompt = render_system_prompt(&hosted, &BACKGROUND_CONTEXT).await?;
    Ok(Some(json!({ "systemPrompt": prompt })))
  }

  pub(crate) async fn handle_get_chat_view(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let view = if hosted.deps().memory.as_ref().is_some() {
      pinned_chat_view(&hosted).await?
    } else {
      None
    };
    Ok(Some(serde_json::to_value(
      eukhe_types::daemon::ChatViewReply { view },
    )?))
  }

  pub(crate) async fn handle_get_memory(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let zoom = memory_zoom(payload, "zoom")?;
    let memory = if let Some(memory) = hosted.deps().memory.as_ref() {
      Some(memory_snapshot(memory, zoom, &self.config.agent_dir).await?)
    } else {
      None
    };
    Ok(Some(serde_json::to_value(MemoryReply { memory })?))
  }

  pub(crate) async fn handle_get_memory_tree(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let node = memory_zoom(payload, "node")?;
    let tree = if let Some(memory) = hosted.deps().memory.as_ref() {
      Some(memory_tree(memory, node, &self.config.agent_dir).await?)
    } else {
      None
    };
    Ok(Some(serde_json::to_value(MemoryTreeReply { tree })?))
  }

  pub(crate) async fn handle_get_tool_definition(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(name) = payload.get("name").and_then(Value::as_str) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "get_tool_definition requires a name",
      )));
    };
    let agent = hosted.main()?.agent(&BACKGROUND_CONTEXT).await?;
    let mut data = serde_json::Map::new();
    if let Some(tool) = agent.tools.iter().find(|tool| tool.name == name) {
      data.insert(
        "toolDefinition".to_string(),
        json!({
            "name": tool.name,
            "label": tool.name,
            "description": tool.description,
            "parameters": serde_json::to_value(&tool.parameters).unwrap_or(Value::Null),
        }),
      );
    }
    Ok(Some(Value::Object(data)))
  }

  pub(crate) async fn handle_get_available_models(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let models = hosted
      .deps()
      .models
      .get_available(None, AuthOperationOptions::default())
      .await?;
    Ok(Some(json!({ "models": models })))
  }
}

async fn pinned_chat_view(hosted: &HostedSession) -> SessionResult<Option<ChatViewSnapshot>> {
  let main = hosted.main()?;
  let Some(call) = eukhe_core::orchestration::optchat::pinned_call(
    hosted.harness(),
    main.id(),
    &BACKGROUND_CONTEXT,
  )
  .await?
  .filter(|call| !call.pieces.is_empty()) else {
    return Ok(None);
  };
  let text = call.pieces.concat();
  Ok(Some(ChatViewSnapshot {
    lines: u64::try_from(text.lines().count().saturating_sub(2)).unwrap_or(u64::MAX),
    bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
    messages: call.through,
    text,
  }))
}

fn memory_zoom(payload: &Value, key: &str) -> anyhow::Result<Option<MemoryZoom>> {
  serde::Deserialize::deserialize(payload.get(key).unwrap_or(&Value::Null))
    .map_err(|error| anyhow::anyhow!("invalid {key}: {error}"))
}

pub struct ContextMeter {
  pub(crate) window: u64,
  pub(crate) tokenizer: Arc<Tokenizer>,
}

impl ContextMeter {
  pub(crate) fn of_model(model: &Model) -> Option<Self> {
    (model.context_window > 0).then(|| Self {
      window: model.context_window,
      tokenizer: model_tokenizer(model),
    })
  }
}

pub(crate) fn mirror_context_rows(
  entries: &[Arc<EntryRecord>],
) -> impl Iterator<Item = Value> + '_ {
  let marker = entries.iter().rposition(|entry| entry.head.is_some());
  let summary = marker.and_then(|position| {
    let tokens_before = entries[..position]
      .iter()
      .rev()
      .map(Arc::as_ref)
      .find_map(assistant_context_tokens)
      .unwrap_or(0);
    entry_wire_message_with(&entries[position], tokens_before)
  });
  let start = marker.and_then(|position| entries[position].head);
  let kept = entries
    .iter()
    .map(Arc::as_ref)
    .filter(move |entry| entry.head.is_none() && start.is_none_or(|start| entry.id >= start));
  summary.into_iter().chain(transcript_rows(kept))
}

pub(crate) fn context_usage(view: &ContextView, meter: &ContextMeter) -> Value {
  let tokens = context_tokens(view, &[], &meter.tokenizer);
  #[expect(
    clippy::cast_precision_loss,
    reason = "TS computes the percentage over JS doubles"
  )]
  let percent = tokens as f64 / meter.window as f64 * 100.0;
  json!({ "tokens": tokens, "contextWindow": meter.window, "percent": percent })
}

async fn memory_snapshot(
  memory: &eukhe_core::session::memory::Memory,
  zoom: Option<MemoryZoom>,
  agent_dir: &std::path::Path,
) -> anyhow::Result<MemorySnapshot> {
  let text = if let Some(MemoryZoom { id, count }) = zoom {
    memory.zoom(id, count).await?.text
  } else {
    unframed_view(&memory.render().await?.text).to_string()
  };
  Ok(MemorySnapshot {
    status: memory_status(memory, agent_dir).await?,
    text,
  })
}

async fn memory_status(
  memory: &eukhe_core::session::memory::Memory,
  agent_dir: &std::path::Path,
) -> anyhow::Result<MemoryStatusSnapshot> {
  let status = memory.status().await?;
  Ok(MemoryStatusSnapshot {
    messages: status.messages,
    lines: status.view_lines,
    view_bytes: status.view_bytes,
    unsummarized: status.unsummarized,
    running: status.running,
    model: eukhe_core::session::memory::configured_memory_model(agent_dir),
    last_error: status.last_error,
  })
}

async fn memory_tree(
  memory: &eukhe_core::session::memory::Memory,
  node: Option<MemoryZoom>,
  agent_dir: &std::path::Path,
) -> anyhow::Result<MemoryTree> {
  Ok(MemoryTree {
    status: memory_status(memory, agent_dir).await?,
    node,
    level: memory.tree(node).await?,
  })
}

fn unframed_view(text: &str) -> &str {
  let body = text.strip_prefix("<chat>\n").unwrap_or(text);
  let body = body.strip_suffix("</chat>").unwrap_or(body);
  body.strip_suffix('\n').unwrap_or(body)
}

async fn render_system_prompt(hosted: &HostedSession, cx: &Context) -> SessionResult<String> {
  let main = hosted.main()?;
  let agent = Arc::new(main.agent(cx).await?);
  let view = main
    .context(cx, eukhe_durable::harness::types::ContextOptions::default())
    .await?;
  let shown: IndexMap<String, String> = get_current_system_message(&view.messages)
    .and_then(|message| message.sections)
    .map_or_default(|sections| {
      sections
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
        .collect()
    });
  let input = PromptInput {
    conversation_id: main.id(),
    agent: Arc::clone(&agent),
    tokenizer: agent
      .model
      .as_ref()
      .and_then(|model| {
        hosted
          .deps()
          .models
          .get_model(&model.provider, &model.model_id)
      })
      .map_or_else(Tokenizer::unknown_model, |model| model_tokenizer(&model)),
    env: None,
    shown,
    read: Arc::new(hosted.harness().clone()),
  };
  let mut parts = Vec::with_capacity(agent.sections.len());
  for section in &agent.sections {
    let text = match (section.render)(&input, cx).await {
      Ok(Some(text)) => {
        if section.tag == Some(false) {
          text
        } else {
          let key = &section.key;
          format!("<{key}>\n{text}\n</{key}>")
        }
      }
      Ok(None) => continue,
      Err(error) => {
        if cx.aborted() {
          return Err(error);
        }
        if let Some(kept) = input.shown.get(&section.key) {
          kept.clone()
        } else {
          continue;
        }
      }
    };
    if !text.is_empty() {
      parts.push(text);
    }
  }
  Ok(parts.join("\n\n"))
}

mod usage;

pub(crate) use usage::{branch_usage, empty_usage, ledger_usage, worker_model_registry};

mod resources;
pub(crate) use resources::connection_commands;

#[cfg(test)]
mod state_getters_tests;
