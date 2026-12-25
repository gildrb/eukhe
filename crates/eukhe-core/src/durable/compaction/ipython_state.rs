use std::future::Future;
use std::pin::Pin;

use eukhe_types::session::CustomMessage;

use crate::autonomous::now_millis;
use crate::durable::observe::compaction_trace::trace;
use crate::kernel::provisioner::IpythonKernelProvisioner;

/// The notice's `customType` (TS `ipython_state`).
pub const IPYTHON_STATE_CUSTOM_TYPE: &str = "ipython_state";

/// How long the namespace listing may take before it is abandoned (TS
/// `KERNEL_STATE_LISTING_TIMEOUT_MS`): a stuck kernel degrades the notice
/// to the no-detail arm rather than hanging the compaction.
pub const KERNEL_STATE_LISTING_TIMEOUT_MS: u64 = 5_000;

/// The kernel-state view the post-compaction notice reads: TS
/// `IpythonKernelProvisioner`'s `hasRunningKernel` /
/// `pruneOversizedVariables` / `listNamespaceNames` trio, narrowed to what
/// the notice needs. Implementations never fail: a missing or broken
/// kernel reports `false`/`None` and the notice adapts (TS wraps every
/// call in `?.` and `.catch(() => null)`). Object-safe on purpose (the
/// session holds `Arc<dyn CompactionKernelProbe>` and tests inject a
/// scripted probe), hence boxed futures.
pub trait CompactionKernelProbe: Send + Sync {
  /// Whether a kernel has finished starting and is currently running.
  fn has_running_kernel(&self) -> bool;
  /// Persist the namespace, then remove variables above the
  /// per-variable snapshot limit; the pruned names, or `None` when no
  /// kernel/snapshot target exists.
  fn prune_oversized_variables(
    &self,
  ) -> Pin<Box<dyn Future<Output = Option<Vec<String>>> + Send + '_>>;
  /// Live user-defined top-level names, or `None` when the listing
  /// failed or no kernel is running.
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

/// The notice text (TS `_syncKernelStateAfterCompaction`'s builder): the
/// `[python-state]` header, the persistence statement, the pruning
/// disclosure, and the live-names detail. `names` is `None` when the
/// listing failed on a kernel that is still running (the notice lands
/// without the detail arm, TS `names === null`); `pruned` carries the
/// names removed above the per-variable snapshot limit.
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

/// The durable notice row: display false, no details (TS appends
/// `appendCustomMessageEntry(customType, content, display, undefined)`).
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

/// Capture the notice content after a compaction (TS
/// `_syncKernelStateAfterCompaction`'s probe half): prune, list the live
/// names under the listing timeout, and decide whether the notice lands.
/// `None` when no kernel is running, or when a failed listing belongs to
/// a kernel that stopped mid-probe.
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
#[path = "ipython_state_tests.rs"]
mod tests;
