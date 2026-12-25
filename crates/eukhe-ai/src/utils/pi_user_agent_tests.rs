use super::*;

#[test]
fn formats_platform_release_and_arch() {
  let agent = get_pi_user_agent();
  assert!(agent.starts_with(&format!("pi ({} ", node_platform())));
  assert!(agent.ends_with(&format!("; {})", node_arch())));
  assert_ne!(node_release().len(), 0);
}
