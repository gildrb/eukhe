use super::*;

#[test]
fn expands_tilde() {
  let _env = env_lock();
  std::env::set_var("HOME", "/home/tester");
  assert_eq!(expand_tilde_path("~"), PathBuf::from("/home/tester"));
  assert_eq!(
    expand_tilde_path("~/sessions"),
    PathBuf::from("/home/tester/sessions")
  );
  assert_eq!(expand_tilde_path("/abs/path"), PathBuf::from("/abs/path"));
  assert_eq!(expand_tilde_path("~foo"), PathBuf::from("~foo"));
}
