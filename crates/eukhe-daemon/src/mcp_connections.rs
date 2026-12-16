//! The worker arm behind the `get_mcp_connections` command: the roster,
//! the resolved service catalog, and the api-key credential catalog the
//! interactive client's `/mcp` view renders — every configured connection
//! (built-in catalog plus user-declared servers) with its connected state,
//! the service-catalog cards and the stored-key credentials over the same
//! fresh local state (the TS picker builds both from local reads on every
//! open, never a kernel round-trip; connected rows carry their record-held
//! tool count).

use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{anyhow, bail};
use eukhe_core::mcp::McpManager;
use serde_json::{json, Value};

use crate::worker::{CommandResult, Worker};

impl Worker {
    /// The hosted session's MCP manager (the one its prompt gating and
    /// kernel MCP bridge read).
    fn mcp_manager(&self) -> anyhow::Result<Arc<Mutex<McpManager>>> {
        Ok(Arc::clone(&self.ready_session()?.deps().mcp))
    }

    /// `get_mcp_connections`: the roster from the session's MCP manager
    /// (auth gating over settings plus the built-in catalog) and the
    /// resolved service-catalog views, from ONE fresh local read — the
    /// manager reloads the auth store and re-resolves its integrations and
    /// catalog first (TS `buildServiceCatalogViews` re-reads the store and
    /// re-resolves the catalog on every open), so an externally changed
    /// settings file, a record another process wrote, or a credential the
    /// interactive client just stored is visible on the next open. The
    /// roster read gates through the auth store, whose snapshot takes a
    /// blocking lock — never on the runtime.
    pub(crate) async fn handle_get_mcp_connections(&self) -> CommandResult {
        let manager = self.mcp_manager()?;
        let (roster, services, diagnostics) = tokio::task::spawn_blocking(move || {
            let mut manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
            // The auth store re-read comes FIRST: the interactive client
            // stores credentials through its own storage instance (the
            // `/mcp` login flows run client-side), so the view's reads
            // must reload the store to see them.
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

    /// `set_mcp_static_token`: the inline paste flow's install step. Stores
    /// the credential bound to the service endpoint (the pin), verifies with
    /// a real handshake, and persists the connection record.
    pub(crate) async fn handle_set_mcp_static_token(&self, payload: &Value) -> CommandResult {
        let manager = self.mcp_manager()?;
        let Some(server) = payload.get("server").and_then(Value::as_str) else {
            bail!("set_mcp_static_token requires a server");
        };
        let Some(token) = payload.get("token").and_then(Value::as_str) else {
            bail!("set_mcp_static_token requires a token");
        };
        // Gather under a short manager lock; the install (credential store +
        // handshake probe) awaits without holding it.
        let inputs = {
            let manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
            manager.paste_install_inputs(server)?
        };
        let outcome = eukhe_core::mcp::install_static_token(inputs, token).await?;
        Ok(Some(json!({
            "server": server,
            "endpoint": outcome.endpoint,
            "verified": outcome.verified,
            "toolCount": outcome.tool_count,
            "error": outcome.error,
        })))
    }

    /// `remove_mcp_connection`: remove one connection's credential and its
    /// connection record (the durable endpoint pin) in one step — the
    /// view's remove-account action.
    pub(crate) async fn handle_remove_mcp_connection(&self, payload: &Value) -> CommandResult {
        let manager = self.mcp_manager()?;
        let Some(server) = payload.get("server").and_then(Value::as_str) else {
            bail!("remove_mcp_connection requires a server");
        };
        let handles = {
            let manager = manager.lock().unwrap_or_else(PoisonError::into_inner);
            manager.connection_handles()
        };
        eukhe_core::mcp::remove_mcp_connection(&handles, server).await?;
        Ok(Some(json!({ "server": server })))
    }
}
