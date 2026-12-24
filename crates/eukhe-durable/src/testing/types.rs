use std::fmt;
use std::sync::Arc;

use futures::future::BoxFuture;

use crate::env::ExecutionEnv;
use crate::types::Storage;

pub type StorageTest = Box<dyn FnOnce(Arc<dyn Storage>) -> BoxFuture<'static, ()> + Send>;

pub type StorageConformanceProvider =
  Arc<dyn Fn(StorageTest) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Clone)]
pub struct StorageConformanceOptions {
  pub with_storage: StorageConformanceProvider,
}

impl fmt::Debug for StorageConformanceOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("StorageConformanceOptions")
      .finish_non_exhaustive()
  }
}

pub struct StorageConformanceCase {
  pub name: &'static str,
  pub(super) run: Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>,
}

impl StorageConformanceCase {
  #[must_use]
  pub fn run(&self) -> BoxFuture<'static, ()> {
    (self.run)()
  }
}

impl fmt::Debug for StorageConformanceCase {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("StorageConformanceCase")
      .field("name", &self.name)
      .finish_non_exhaustive()
  }
}

pub type EnvTest = Box<dyn FnOnce(Arc<dyn ExecutionEnv>) -> BoxFuture<'static, ()> + Send>;

pub type EnvConformanceProvider = Arc<dyn Fn(EnvTest) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Clone)]
pub struct EnvConformanceOptions {
  pub with_env: EnvConformanceProvider,
  pub shell: Option<Vec<String>>,
  pub symlinks: Option<bool>,
}

impl fmt::Debug for EnvConformanceOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("EnvConformanceOptions")
      .field("shell", &self.shell)
      .field("symlinks", &self.symlinks)
      .finish_non_exhaustive()
  }
}

pub struct EnvConformanceCase {
  pub name: &'static str,
  pub timeout_ms: Option<u64>,
  pub(super) run: Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>,
}

impl EnvConformanceCase {
  #[must_use]
  pub fn run(&self) -> BoxFuture<'static, ()> {
    (self.run)()
  }
}

impl fmt::Debug for EnvConformanceCase {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("EnvConformanceCase")
      .field("name", &self.name)
      .field("timeout_ms", &self.timeout_ms)
      .finish_non_exhaustive()
  }
}
