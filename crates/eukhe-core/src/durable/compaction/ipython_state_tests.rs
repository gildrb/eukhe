use super::*;
use eukhe_types::session::AgentMessage as SessionAgentMessage;

/// A scripted kernel probe: whether a kernel runs, what pruning removed,
/// and which names the listing reports (TS's structural test double for
/// `_ipythonKernelProvisioner`).
struct ScriptedProbe {
  running: std::sync::atomic::AtomicBool,
  pruned: Option<Vec<String>>,
  names: Option<Vec<String>>,
  /// `None` keeps reporting `running` on the post-listing recheck.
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
  // An empty namespace spells the no-names arm.
  assert_eq!(
            notice_content(None, Some(&[])),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. You have not defined any names yet."
        );
  // A failed listing on a still-running kernel lands the notice
  // without a detail arm (TS `names === null`).
  assert_eq!(
            notice_content(Some(&["large_text".to_string()]), None),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. Variables above the per-variable snapshot limit were removed: large_text."
        );
  // Several names join comma-separated; nothing pruned keeps the
  // prune sentence out.
  assert_eq!(
            notice_content(None, Some(&["alpha".to_string(), "beta".to_string()])),
            "[python-state]\n\nYour Python kernel persisted through compaction; its remaining variables, imports, and helpers are still available. These names are still defined: alpha, beta."
        );
  // An empty prune list is no disclosure either.
  assert!(
    notice_content(Some(&[]), Some(&["v".to_string()])).contains("still available. These names")
  );
}

/// The durable row shape (TS `appendCustomMessageEntry(customType,
/// content, display, undefined)`): display false, no `details` key on
/// the wire, and the custom role wrapper around it.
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

/// The capture guards (TS `_syncKernelStateAfterCompaction`'s early
/// returns): an idle kernel never produces a notice, and a listing
/// that failed while the kernel stopped mid-probe lands nothing.
#[tokio::test]
async fn capture_guards_match_ts() {
  let idle = ScriptedProbe::idle();
  assert_eq!(capture_notice_content(&idle).await, None);
  // A failed listing on a kernel that stopped mid-probe: no notice.
  let stopped = ScriptedProbe {
    names: None,
    stopped_during_listing: true,
    ..ScriptedProbe::running(None, None)
  };
  assert_eq!(capture_notice_content(&stopped).await, None);
  // A failed listing on a still-running kernel: the notice lands
  // without the detail arm.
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
