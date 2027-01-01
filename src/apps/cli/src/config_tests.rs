use super::*;

#[test]
fn expands_tilde() {
  let _env = env_lock();
  let Some(home) = eukhe_platform::home_dir() else {
    return;
  };
  assert_eq!(expand_tilde_path("~"), home);
  assert_eq!(expand_tilde_path("~/sessions"), home.join("sessions"));
  assert_eq!(expand_tilde_path("/abs/path"), PathBuf::from("/abs/path"));
  assert_eq!(expand_tilde_path("~foo"), PathBuf::from("~foo"));
}
