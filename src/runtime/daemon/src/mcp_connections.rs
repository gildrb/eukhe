use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{anyhow, bail};
use eukhe_core::providers::mcp::McpManager;
use serde_json::{json, Value};

use crate::worker::{CommandResult, Worker};

impl Worker {
  fn mcp_manager(&self) -> anyhow::Result<Arc<Mutex<McpManager>>> {
    Ok(Arc::clone(&self.ready_session()?.deps().mcp))
  }

  pub(crate) async fn handle_get_mcp_connections(&self) -> CommandResult {
    let manager = self.mcp_manager()?;
    let (roster, services, diagnostics) = tokio::task::spawn_blocking(move || {
      let mut manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
      manager.reload_auth_storage();
      manager.refresh();
      (
        manager.connection_roster(),
        manager.service_catalog_views(),
        manager.service_catalog_diagnostics().to_vec(),
      )
    })
    .await
    .map_err(|error| anyhow!("MCP roster read failed: {error}"))?;
    let connections: Vec<Value> = roster
      .into_iter()
      .map(|entry| serde_json::to_value(&entry).unwrap_or(Value::Null))
      .collect();
    let services = serde_json::to_value(&services).unwrap_or(Value::Array(Vec::new()));
    Ok(Some(json!({
        "connections": connections,
        "services": services,
        "catalogDiagnostics": diagnostics,
    })))
  }

  pub(crate) async fn handle_set_mcp_static_token(&self, payload: &Value) -> CommandResult {
    let manager = self.mcp_manager()?;
    let Some(server) = payload.get("server").and_then(Value::as_str) else {
      bail!("set_mcp_static_token requires a server");
    };
    let Some(token) = payload.get("token").and_then(Value::as_str) else {
      bail!("set_mcp_static_token requires a token");
    };
    let inputs = {
      let manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
      manager.paste_install_inputs(server)?
    };
    let outcome = eukhe_core::providers::mcp::install_static_token(inputs, token).await?;
    Ok(Some(json!({
        "server": server,
        "endpoint": outcome.endpoint,
        "verified": outcome.verified,
        "toolCount": outcome.tool_count,
        "error": outcome.error,
    })))
  }

  pub(crate) async fn handle_remove_mcp_connection(&self, payload: &Value) -> CommandResult {
    let manager = self.mcp_manager()?;
    let Some(server) = payload.get("server").and_then(Value::as_str) else {
      bail!("remove_mcp_connection requires a server");
    };
    let handles = {
      let manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
      manager.connection_handles()
    };
    eukhe_core::providers::mcp::remove_mcp_connection(&handles, server).await?;
    Ok(Some(json!({ "server": server })))
  }
}
