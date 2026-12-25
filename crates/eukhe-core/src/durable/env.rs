use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_durable::env::{ExecutionEnv, NativeExecutionEnv, NativeExecutionEnvOptions};
use eukhe_durable::harness::types::{EnvFactory, EnvTarget};
use futures::FutureExt;

/// An [`EnvFactory`] building a [`NativeExecutionEnv`] at the conversation's
/// agent `cwd`, else at `session_cwd`. One environment per directory is
/// kept for the session, so the commands it starts are tracked together.
#[must_use]
pub fn env_factory(session_cwd: &Path) -> EnvFactory {
  let session_cwd = session_cwd.to_string_lossy().into_owned();
  let envs: Arc<Mutex<HashMap<String, Arc<dyn ExecutionEnv>>>> = Arc::default();
  Arc::new(move |target: EnvTarget, _cx| {
    let cwd = target.cwd.unwrap_or_else(|| session_cwd.clone());
    let env = Arc::clone(
      envs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(cwd)
        .or_insert_with_key(|cwd| {
          Arc::new(NativeExecutionEnv::new(NativeExecutionEnvOptions {
            cwd: cwd.clone(),
            ..NativeExecutionEnvOptions::default()
          }))
        }),
    );
    futures::future::ready(Ok(Some(env))).boxed()
  })
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
