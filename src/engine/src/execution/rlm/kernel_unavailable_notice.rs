use std::path::Path;

use crate::execution::kernel::transport::KernelTransport;
use crate::execution::kernel::KernelUnavailable;
use crate::resources::settings::SettingsManager;

pub const KERNEL_UNAVAILABLE_CUSTOM_TYPE: &str = "kernel_unavailable";

pub(crate) async fn probe(
  kernel_python: Option<&Path>,
  settings: &SettingsManager,
) -> Option<KernelUnavailable> {
  if kernel_python.is_some() {
    return None;
  }
  match KernelTransport::from_setting(settings.get_kernel_transport().as_ref()) {
    Ok(KernelTransport::Local) => crate::execution::kernel::kernel_unavailable().await,
    Ok(_) | Err(_) => None,
  }
}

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
