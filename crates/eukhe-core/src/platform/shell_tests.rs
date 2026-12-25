use super::*;

/// A relative `shellPath` is refused even when it names an existing
/// file relative to the current directory (the crate root's
/// `Cargo.toml` here): it would resolve against whatever directory the
/// command runs in, which a cloned repository controls.
#[test]
fn relative_custom_shell_path_is_rejected() {
  assert!(Path::new("Cargo.toml").exists());
  let error = get_shell_config(Some("Cargo.toml")).unwrap_err();
  assert_eq!(
    error.to_string(),
    "shellPath must be an absolute path, got: Cargo.toml"
  );
}
