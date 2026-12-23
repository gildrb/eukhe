mod env_conformance;
pub mod rng;
mod storage_conformance;
mod types;

/// What a joined task panicked with (`"panicked"` when it carried no
/// message); a cancelled task reports its error.
fn panic_message(error: tokio::task::JoinError) -> String {
  match error.try_into_panic() {
    Ok(panic) => panic
      .downcast_ref::<String>()
      .cloned()
      .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
      .unwrap_or_else(|| "panicked".to_owned()),
    Err(error) => error.to_string(),
  }
}

pub use env_conformance::{create_env_conformance, run_env_conformance};
pub use storage_conformance::{create_storage_conformance, run_storage_conformance};
pub use types::{
  EnvConformanceCase, EnvConformanceOptions, EnvConformanceProvider, EnvTest,
  StorageConformanceCase, StorageConformanceOptions, StorageConformanceProvider, StorageTest,
};
