mod access;
mod assets;
mod bridge;
mod command_policy;
mod http;
mod pairing;
mod protocol;

pub use pairing::{opener_page, pairing_token, PairingToken, Rotation};

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use anyhow::Context;
use serde_json::{Map, Value};

use eukhe_client::saved_sessions::DaemonLauncher;

#[derive(Debug, Clone, PartialEq)]
pub struct DashboardConfig {
  pub socket_path: PathBuf,
  pub session_dir: PathBuf,
  pub new_session_cwd: PathBuf,
  pub create_config: Map<String, Value>,
  pub allowed_hosts: Vec<String>,
  pub token_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
  Free,
  Fixed(u16),
}

/// # Errors
#[tracing::instrument]
pub async fn bind(port: Port) -> anyhow::Result<tokio::net::TcpListener> {
  let port_number = match port {
    Port::Free => 0,
    Port::Fixed(port) => port,
  };
  let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port_number));
  tokio::net::TcpListener::bind(address)
    .await
    .with_context(|| format!("listen on {address}"))
}

/// # Errors
#[tracing::instrument(skip_all)]
pub async fn serve(
  listener: tokio::net::TcpListener,
  config: DashboardConfig,
  launcher: impl DaemonLauncher,
) -> anyhow::Result<()> {
  http::serve(
    listener,
    std::sync::Arc::new(config),
    std::sync::Arc::new(launcher),
  )
  .await
}
