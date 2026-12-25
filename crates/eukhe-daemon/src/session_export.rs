use eukhe_chord::context::BACKGROUND_CONTEXT;
use serde_json::{json, Value};

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::worker::SessionSlot;

/// The `export_*` command set over the hosted session's main conversation.
pub(crate) struct ExportCommands {
  session: SessionSlot,
}

/// Which file an export writes.
#[derive(Clone, Copy)]
enum ExportFormat {
  Html,
  Jsonl,
}

impl ExportFormat {
  fn command(self) -> &'static str {
    match self {
      ExportFormat::Html => "export_html",
      ExportFormat::Jsonl => "export_jsonl",
    }
  }
}

impl ExportCommands {
  pub(crate) fn new(session: SessionSlot) -> Self {
    ExportCommands { session }
  }

  /// `export_html`: render the session to a standalone HTML file; the
  /// response carries the written path (TS `{ path }`).
  pub(crate) async fn export_html(&self, payload: &Value) -> DaemonResponse {
    self.export(ExportFormat::Html, payload).await
  }

  /// `export_jsonl`: the main conversation's history re-chained linearly
  /// into a JSONL file; the response carries the resolved path (TS
  /// `{ path }`).
  pub(crate) async fn export_jsonl(&self, payload: &Value) -> DaemonResponse {
    self.export(ExportFormat::Jsonl, payload).await
  }

  async fn export(&self, format: ExportFormat, payload: &Value) -> DaemonResponse {
    let command = format.command();
    let Some(hosted) = self.session.get() else {
      return response_failure(None, command, "Session is still initializing", None);
    };
    let output_path = payload.get("outputPath").and_then(Value::as_str);
    let written = async {
      let main = hosted.main()?;
      let cx = &BACKGROUND_CONTEXT;
      match format {
        ExportFormat::Html => {
          let themes = durable::ExportThemes::from_payload(payload);
          durable::export_html(hosted.deps(), &main, output_path, themes, cx).await
        }
        ExportFormat::Jsonl => durable::export_jsonl(hosted.deps(), &main, output_path, cx).await,
      }
    }
    .await;
    (written).map_or_else(
      |error| response_failure(None, command, &format!("{error:#}"), None),
      |path| response_success(None, command, Some(json!({ "path": path }))),
    )
  }
}

pub(crate) mod durable;

#[cfg(test)]
#[path = "session_export_tests.rs"]
mod tests;
