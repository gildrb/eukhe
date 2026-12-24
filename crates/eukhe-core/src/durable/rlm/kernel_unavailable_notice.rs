use std::path::Path;

use crate::kernel::transport::KernelTransport;
use crate::kernel::KernelUnavailable;
use crate::settings::SettingsManager;

/// The `customType` of the row that carried the notice before it became
/// a notification. No open writes it any more; a session stored with one
/// still opens, and the row stays display-only (never model context).
pub const KERNEL_UNAVAILABLE_CUSTOM_TYPE: &str = "kernel_unavailable";

/// The session's probe: `None` when the session names its interpreter
/// (`SessionConfig::kernel_python`) or its kernel runs through a
/// `kernelTransport` wrapper (the sandbox's interpreter, not the host's;
/// a setting that does not parse fails at the kernel's creation), else
/// [`crate::kernel::kernel_unavailable`].
pub(crate) async fn probe(
  kernel_python: Option<&Path>,
  settings: &SettingsManager,
) -> Option<KernelUnavailable> {
  if kernel_python.is_some() {
    return None;
  }
  match KernelTransport::from_setting(settings.get_kernel_transport().as_ref()) {
    Ok(KernelTransport::Local) => crate::kernel::kernel_unavailable().await,
    Ok(_) | Err(_) => None,
  }
}

/// The notice text: why the kernel cannot start, what the session lacks,
/// and the fix.
#[must_use]
pub fn notice_text(unavailable: &KernelUnavailable) -> String {
  match unavailable {
        KernelUnavailable::FetchFailed(reason) => format!(
            "The Python kernel cannot start: {reason}\n\
             This session has no `python` tool; the other tools work. The next session tries the fetch again."
        ),
        KernelUnavailable::RuntimeMissing(reason) => format!(
            "The Python kernel cannot start: {reason}. This session has no `python` tool; the other tools work. \
             With rlm/ in place, open the session again."
        ),
    }
}
