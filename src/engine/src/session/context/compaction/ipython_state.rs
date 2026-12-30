use std::future::Future;
use std::pin::Pin;

use eukhe_types::session::CustomMessage;

use crate::execution::kernel::provisioner::IpythonKernelProvisioner;
use crate::orchestration::autonomous::config::now_millis;
use crate::session::observe::compaction_trace::trace;

pub const IPYTHON_STATE_CUSTOM_TYPE: &str = "ipython_state";

pub const KERNEL_STATE_LISTING_TIMEOUT_MS: u64 = 5_000;

pub trait CompactionKernelProbe: Send + Sync {
  fn has_running_kernel(&self) -> bool;
  fn prune_oversized_variables(
    &self,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>>;
  fn list_namespace_names(
    &self,
    signal: Option<crate::execution::kernel::cancellation::AbortSignal>,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>>;
}

impl CompactionKernelProbe for crate::execution::kernel::provisioner::IpythonKernelProvisioner {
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
    signal: Option<crate::execution::kernel::cancellation::AbortSignal>,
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
  let signal = crate::execution::kernel::cancellation::AbortSignal::new();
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
#[path = "ipython_state_tests.rs"]
mod tests;
