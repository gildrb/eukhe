use std::future::Future;
use std::pin::Pin;

use eukhe_types::session::CustomMessage;

use crate::autonomous::now_millis;
use crate::durable::observe::compaction_trace::trace;
use crate::kernel::provisioner::IpythonKernelProvisioner;

pub const IPYTHON_STATE_CUSTOM_TYPE: &str = "ipython_state";

pub const KERNEL_STATE_LISTING_TIMEOUT_MS: u64 = 5_000;

pub trait CompactionKernelProbe: Send + Sync {
  fn has_running_kernel(&self) -> bool;
  fn prune_oversized_variables(
    &self,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>>;
  fn list_namespace_names(
    &self,
    signal: Option<crate::kernel::cancellation::AbortSignal>,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>>;
}

impl CompactionKernelProbe for crate::kernel::provisioner::IpythonKernelProvisioner {
  fn has_running_kernel(&self) -> bool {
    IpythonKernelProvisioner::has_running_kernel(self)
  }
  fn prune_oversized_variables(
    &self,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>> {
    Box::pin(async move { IpythonKernelProvisioner::prune_oversized_variables(self).await })
  }
  fn list_namespace_names(
    &self,
    signal: Option<crate::kernel::cancellation::AbortSignal>,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>> {
    Box::pin(async move { IpythonKernelProvisioner::list_namespace_names(self, signal).await })
  }
}

#[must_use]
pub fn notice_content(pruned: Option<&[String]>, names: Option<&[String]>) -> String {
  let detail = match names {
    None => String::new(),
    Some(names) if !names.is_empty() => {
      format!(" These names are still defined: {}.", names.join(", "))
    }
    Some(_) => " You have not defined any names yet.".to_string(),
  };
  let pruned_detail = match pruned {
    Some(pruned) if !pruned.is_empty() => format!(
      " Variables above the per-variable snapshot limit were removed: {}.",
      pruned.join(", ")
    ),
    _ => String::new(),
  };
  format!(
        "[python-state]

Your Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available.{pruned_detail}{detail}"
    )
}

#[must_use]
pub fn notice_message(content: String) -> CustomMessage {
  CustomMessage {
    custom_type: IPYTHON_STATE_CUSTOM_TYPE.to_string(),
    content: eukhe_types::ai::UserContent::Text(content),
    display: false,
    details: None,
    timestamp: now_millis(),
    rest: serde_json::Map::default(),
  }
}

pub async fn capture_notice_content(probe: &dyn CompactionKernelProbe) -> Option<String> {
  if !probe.has_running_kernel() {
    return None;
  }
  let pruned = probe.prune_oversized_variables().await;
  trace(
    "compact.kernel_pruned",
    &serde_json::json!({
        "pruned": pruned.as_ref().map(std::vec::Vec::len),
    }),
  );
  let signal = crate::kernel::cancellation::AbortSignal::new();
  let timer = {
    let signal = signal.clone();
    tokio::spawn(async move {
      tokio::time::sleep(std::time::Duration::from_millis(
        KERNEL_STATE_LISTING_TIMEOUT_MS,
      ))
      .await;
      signal.abort();
    })
  };
  let names = probe.list_namespace_names(Some(signal)).await;
  timer.abort();
  trace(
    "compact.kernel_listed",
    &serde_json::json!({
        "names": names.as_ref().map(std::vec::Vec::len),
    }),
  );
  if names.is_none() && !probe.has_running_kernel() {
    return None;
  }
  Some(notice_content(pruned.as_deref(), names.as_deref()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::session::AgentMessage as SessionAgentMessage;

  struct ScriptedProbe {
    running: std::sync::atomic::AtomicBool,
    pruned: Option<Vec<String>>,
    names: Option<Vec<String>>,
    stopped_during_listing: bool,
  }

  impl ScriptedProbe {
    fn running(pruned: Option<Vec<String>>, names: Option<Vec<String>>) -> Self {
      Self {
        running: std::sync::atomic::AtomicBool::new(true),
        pruned,
        names,
        stopped_during_listing: false,
      }
    }
    fn idle() -> Self {
      Self {
        running: std::sync::atomic::AtomicBool::new(false),
        pruned: None,
        names: None,
        stopped_during_listing: false,
      }
    }
  }

  impl CompactionKernelProbe for ScriptedProbe {
    fn has_running_kernel(&self) -> bool {
      self.running.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn prune_oversized_variables(
      &self,
    ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>> {
      let pruned = self.pruned.clone();
      Box::pin(async move { pruned })
    }
    fn list_namespace_names(
      &self,
      _signal: Option<crate::kernel::cancellation::AbortSignal>,
    ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>> {
      if self.stopped_during_listing {
        self
          .running
          .store(false, std::sync::atomic::Ordering::SeqCst);
      }
      let names = self.names.clone();
      Box::pin(async move { names })
    }
  }

  #[test]
  fn notice_content_matches_the_ts_text() {
    assert_eq!(
            notice_content(
                Some(&["large_text".to_string()]),
                Some(&["small_value".to_string()]),
            ),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. Variables above the per-variable snapshot limit were removed: large_text. These names are still defined: small_value."
        );
    assert_eq!(
            notice_content(None, Some(&[])),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. You have not defined any names yet."
        );
    assert_eq!(
            notice_content(Some(&["large_text".to_string()]), None),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. Variables above the per-variable snapshot limit were removed: large_text."
        );
    assert_eq!(
            notice_content(None, Some(&["alpha".to_string(), "beta".to_string()])),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. These names are still defined: alpha, beta."
        );
    assert!(
      notice_content(Some(&[]), Some(&["v".to_string()])).contains("still available. These names")
    );
  }

  #[test]
  fn notice_row_is_display_false_without_details() {
    let row = notice_message(notice_content(None, Some(&["v".to_string()])));
    assert_eq!(row.custom_type, IPYTHON_STATE_CUSTOM_TYPE);
    assert!(!row.display);
    assert_eq!(row.details, None);
    let wire = serde_json::to_value(SessionAgentMessage::Custom(row)).unwrap();
    assert_eq!(wire["role"], "custom");
    assert_eq!(wire["customType"], "ipython_state");
    assert_eq!(wire["display"], false);
    assert!(wire.get("details").is_none());
    assert_eq!(
            wire["content"],
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. These names are still defined: v."
        );
  }

  #[tokio::test]
  async fn capture_guards_match_ts() {
    let idle = ScriptedProbe::idle();
    assert_eq!(capture_notice_content(&idle).await, None);
    let stopped = ScriptedProbe {
      names: None,
      stopped_during_listing: true,
      ..ScriptedProbe::running(None, None)
    };
    assert_eq!(capture_notice_content(&stopped).await, None);
    let listing_failed = ScriptedProbe::running(None, None);
    let content = capture_notice_content(&listing_failed).await;
    assert_eq!(
            content,
            Some(
                "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available."
                    .to_string()
            )
        );
  }
}
