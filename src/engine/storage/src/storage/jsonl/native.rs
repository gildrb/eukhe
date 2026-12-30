use std::sync::Arc;

use eukhe_chord::context::Context;

use super::storage::{Check, JsonlStorage, JsonlStorageOptions, Writer};
use crate::env::{CreationModes, NativeExecutionEnv, NativeExecutionEnvOptions};
use crate::errors::StorageError;

/// # Errors
pub async fn open_native_jsonl_storage(
  directory: &str,
  cx: &Context,
  options: JsonlStorageOptions,
) -> Result<JsonlStorage, StorageError> {
  JsonlStorage::open_native(directory, Arc::new(native_env()?), cx, options, None).await
}

impl JsonlStorage {
  /// # Errors
  pub async fn open_native(
    directory: &str,
    fs: Arc<NativeExecutionEnv>,
    cx: &Context,
    options: JsonlStorageOptions,
    check: Option<Check<'_>>,
  ) -> Result<Self, StorageError> {
    let absolute = Self::prepare_directory(directory, &*fs, cx).await?;
    let lock = tokio::fs::File::open(&absolute)
      .await
      .map_err(StorageError::failed)?
      .into_std()
      .await;
    lock.try_lock().map_err(|error| match error {
      std::fs::TryLockError::WouldBlock => {
        StorageError::request(format!("Session storage is already active: {absolute}"))
      }
      std::fs::TryLockError::Error(error) => StorageError::failed(error),
    })?;
    let writer = Writer::Exclusive {
      _lease: Box::new(lock),
    };
    Self::open_prepared(absolute, fs, cx, options, writer, check).await
  }
}

pub(super) fn native_env() -> Result<NativeExecutionEnv, StorageError> {
  let cwd = std::env::current_dir().map_err(StorageError::failed)?;
  Ok(NativeExecutionEnv::new(NativeExecutionEnvOptions {
    cwd: cwd.to_string_lossy().into_owned(),
    creation: CreationModes::Private,
    ..NativeExecutionEnvOptions::default()
  }))
}
