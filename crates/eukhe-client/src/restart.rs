use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eukhe_types::daemon::{DAEMON_PROTOCOL_VERSION, DAEMON_SCHEMA_ID};

use crate::daemon_build::{replacement_verdict, Build, Caller, Relation, Replacement};
use crate::daemon_client::DaemonClient;
use crate::launcher::{ask_idle_shutdown, socket_released, IdleAnswer, IdleStop};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
  pub build_version: String,
  pub build_id: String,
  pub protocol_version: u64,
  pub schema_id: String,
}

impl Identity {
  #[must_use]
  pub fn this() -> Self {
    let build = Build::THIS;
    Self {
      build_version: build.version.to_string(),
      build_id: build.id.to_string(),
      protocol_version: DAEMON_PROTOCOL_VERSION,
      schema_id: DAEMON_SCHEMA_ID.to_string(),
    }
  }

  fn build(&self) -> Build<'_> {
    Build {
      version: &self.build_version,
      id: &self.build_id,
    }
  }

  fn wire(&self) -> crate::daemon_build::Wire<'_> {
    crate::daemon_build::Wire {
      protocol_version: self.protocol_version,
      schema_id: &self.schema_id,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
  pub exe: PathBuf,
  pub version: String,
  pub identity: Option<Identity>,
}

pub trait Restarter: Send + Sync {
  fn staged(&self) -> tokio::sync::watch::Receiver<Option<String>>;

  fn take_notice(&self) -> Option<String>;

  /// # Errors
  fn prepare(&self) -> Result<Target, String>;

  fn release_wait(&self) -> Duration;
}

pub type SharedRestarter = Arc<dyn Restarter>;

pub const STAGED_NOTICE: &str = "/restart to apply the downloaded update";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
  Start,
  StartBesideBusyDaemon { daemon_version: String },
  WaitForIdle { daemon_version: String },
  Blocked { daemon_version: String },
}

impl Plan {
  #[must_use]
  pub fn stay_message(&self, target: &Target) -> Option<String> {
    match self {
            Plan::Start | Plan::StartBesideBusyDaemon { .. } => None,
            Plan::WaitForIdle { daemon_version } => Some(format!(
                "eukhe {} is installed. Work is running in the background service (eukhe {daemon_version}), which it cannot attach to: /restart once the work finishes",
                target.version
            )),
            Plan::Blocked { daemon_version } => Some(format!(
                "eukhe {} cannot attach to the running background service (eukhe {daemon_version}): run `eukhe shutdown`, then /restart",
                target.version
            )),
        }
  }
}

pub async fn plan(client: &DaemonClient, target: &Target, release_wait: Duration) -> Plan {
  let daemon = client.daemon_build();
  let daemon_version = || daemon.version.to_string();
  let (speaks, verdict) =
    target
      .identity
      .as_ref()
      .map_or((false, Replacement::Replace), |identity| {
        (
          identity.wire().speaks(client.hello()),
          replacement_verdict(identity.build(), daemon, Caller::Interactive),
        )
      });
  match verdict {
    Replacement::Keep(Relation::Same) => Plan::Start,
    Replacement::Keep(_) if speaks => Plan::Start,
    Replacement::Keep(_) => Plan::Blocked {
      daemon_version: daemon_version(),
    },
    Replacement::Replace => match stop_if_idle(client, release_wait).await {
      IdleStop::Stopped => Plan::Start,
      IdleStop::Busy if speaks => Plan::StartBesideBusyDaemon {
        daemon_version: daemon_version(),
      },
      IdleStop::Busy => Plan::WaitForIdle {
        daemon_version: daemon_version(),
      },
    },
  }
}

async fn stop_if_idle(client: &DaemonClient, release_wait: Duration) -> IdleStop {
  let socket_path = client.socket_path();
  match ask_idle_shutdown(client).await {
    IdleAnswer::NotOffered => IdleStop::Busy,
    IdleAnswer::Agreed => {
      socket_released(socket_path, release_wait).await;
      IdleStop::Stopped
    }
    IdleAnswer::Refused => {
      if crate::daemon_work::in_flight(client).await.is_empty() {
        let _ = client.request_shutdown(/*if_idle*/ None).await;
        IdleStop::after_wait(socket_path, release_wait).await
      } else {
        IdleStop::Busy
      }
    }
    IdleAnswer::Unanswered => IdleStop::after_wait(socket_path, release_wait).await,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn a_daemon_speaks_a_build_only_with_its_protocol_and_schema() {
    let identity = Identity::this();
    let wire = identity.wire();
    let hello =
      |version: u64, schema: &str| json!({"protocol": {"version": version}, "schemaId": schema});
    assert_eq!(
      [
        wire.speaks(&hello(DAEMON_PROTOCOL_VERSION, DAEMON_SCHEMA_ID)),
        wire.speaks(&hello(DAEMON_PROTOCOL_VERSION, "protocol-7-schema-0-x")),
        wire.speaks(&hello(DAEMON_PROTOCOL_VERSION + 1, DAEMON_SCHEMA_ID)),
        wire.speaks(&json!({})),
      ],
      [true, false, false, false]
    );
  }
}
