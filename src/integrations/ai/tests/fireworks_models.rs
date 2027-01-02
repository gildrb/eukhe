use std::sync::{Mutex, PoisonError};

use eukhe_ai::env_api_keys::{find_env_keys, get_env_api_key};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct RestoreEnv(Option<String>);

impl Drop for RestoreEnv {
  fn drop(&mut self) {
    match &self.0 {
      Some(value) => std::env::set_var("FIREWORKS_API_KEY", value),
      None => std::env::remove_var("FIREWORKS_API_KEY"),
    }
  }
}

#[test]
fn resolves_fireworks_api_key_from_the_environment() {
  let _lock = ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
  let _restore = RestoreEnv(std::env::var("FIREWORKS_API_KEY").ok());
  std::env::set_var("FIREWORKS_API_KEY", "test-fireworks-key");

  assert_eq!(
    find_env_keys("fireworks", None),
    Some(vec!["FIREWORKS_API_KEY".to_owned()])
  );
  assert_eq!(
    get_env_api_key("fireworks", None).as_deref(),
    Some("test-fireworks-key")
  );
}
