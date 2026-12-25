use super::*;
use crate::kernel::manager::ReplKernelManager;
use crate::kernel::shared::KernelManagerOptions;

fn manager() -> ReplKernelManager {
  ReplKernelManager::new(KernelManagerOptions::default())
}

fn temp_root(tag: &str) -> std::path::PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-stderr-perms-{}-{tag}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  dir
}

/// The registry the rule gets is the provider and auth code's
/// (`credential_env_vars`, data the laws leave free): which names are
/// credentials and which are provider credentials, in any case, through
/// the real call. A credential leaves a child with no kept name; a
/// provider credential leaves even when kept; a large value and a name
/// of the base that comes twice cross whole.
#[test]
fn the_real_registry_names_the_credentials_of_a_child() {
  let names = [
    "OPENAI_API_KEY",
    "openai_api_key",
    "Aws_Session_Token",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GITHUB_TOKEN",
    "TOKENIZERS_PARALLELISM",
    "MY_APIKEY",
    "client_secret",
    "PGPASSWORD",
    "DB_PASSWD",
    "GPG_PASSPHRASE",
    "TLS_PRIVATE_KEY",
    "S3_ACCESS_KEY",
    "PATH",
    "HOME",
    "SSH_AUTH_SOCK",
    "XAUTHORITY",
    "SSH_ASKPASS",
    "KEYTIMEOUT",
    "AWS_PROFILE",
    "AWS_REGION",
    "COLORTERM",
  ];
  let big = "é".repeat(100_000);
  let base: Vec<(String, String)> = names
    .iter()
    .map(|name| ((*name).to_owned(), big.clone()))
    .chain([("HOME".to_owned(), "/home/user".to_owned())])
    .collect();
  let none = child_env(base.clone(), &HashMap::new(), &KeptCredentials::default());
  let all = child_env(
    base,
    &HashMap::new(),
    &KeptCredentials::new(names.iter().map(|name| (*name).to_owned())),
  );
  // (name, credential, provider credential)
  let found: Vec<(&str, bool, bool)> = names
    .into_iter()
    .map(|name| (name, !none.contains_key(name), !all.contains_key(name)))
    .collect();
  assert_eq!(
    found,
    vec![
      ("OPENAI_API_KEY", true, true),
      ("openai_api_key", true, true),
      ("Aws_Session_Token", true, true),
      ("GOOGLE_API_KEY", true, true),
      ("GOOGLE_APPLICATION_CREDENTIALS", true, true),
      ("GITHUB_TOKEN", true, false),
      ("TOKENIZERS_PARALLELISM", true, false),
      ("MY_APIKEY", true, false),
      ("client_secret", true, false),
      ("PGPASSWORD", true, false),
      ("DB_PASSWD", true, false),
      ("GPG_PASSPHRASE", true, false),
      ("TLS_PRIVATE_KEY", true, false),
      ("S3_ACCESS_KEY", true, false),
      ("PATH", false, false),
      ("HOME", false, false),
      ("SSH_AUTH_SOCK", false, false),
      ("XAUTHORITY", false, false),
      ("SSH_ASKPASS", false, false),
      ("KEYTIMEOUT", false, false),
      ("AWS_PROFILE", false, false),
      ("AWS_REGION", false, false),
      ("COLORTERM", false, false),
    ]
  );
  assert_eq!(none.get("PATH"), Some(&big));
  assert_eq!(none.get("HOME").map(String::as_str), Some("/home/user"));
}

/// Every name of the registry is a provider credential in any case.
#[test]
fn every_registry_name_leaves_a_child_in_any_case() {
  let names: Vec<String> = credential_env_vars().map(str::to_ascii_lowercase).collect();
  let base = names.iter().map(|name| (name.clone(), "x".to_owned()));
  let env = child_env(base, &HashMap::new(), &KeptCredentials::new(names.clone()));
  assert_eq!(env, HashMap::new());
}

#[test]
fn kernel_stderr_log_is_owner_only() {
  let root = temp_root("create");
  let path = root.join("artifacts").join("kernel-stderr.log");
  let log = manager()
    .inner
    .open_stderr_log_at(&path)
    .expect("stderr log opens");
  drop(log);
  assert_eq!(
    crate::platform::perms::file_mode(&path),
    Some(eukhe_types::platform::access::PRIVATE_FILE_MODE)
  );
  assert_eq!(
    crate::platform::perms::file_mode(path.parent().expect("parent")),
    Some(eukhe_types::platform::access::PRIVATE_DIR_MODE)
  );
  let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn kernel_stderr_log_rotation_tightens_a_world_readable_log() {
  use std::io::Write;

  let root = temp_root("rotate");
  let path = root.join("kernel-stderr.log");
  std::fs::create_dir_all(&root).expect("dir");
  let mut loose = std::fs::OpenOptions::new()
    .create(true)
    .write(true)
    .truncate(true)
    .open(&path)
    .expect("loose log");
  {
    use std::os::unix::fs::PermissionsExt;
    let _ = loose.set_permissions(std::fs::Permissions::from_mode(0o644));
  }
  loose
    .write_all(&vec![0u8; (MAX_KERNEL_STDERR_LOG_BYTES + 1) as usize])
    .expect("fill");
  drop(loose);
  let log = manager()
    .inner
    .open_stderr_log_at(&path)
    .expect("stderr log opens");
  drop(log);
  let old = path.with_extension("log.old");
  assert_eq!(
    crate::platform::perms::file_mode(&old),
    Some(eukhe_types::platform::access::PRIVATE_FILE_MODE),
    "the rotated file holds the historical exception payloads"
  );
  assert_eq!(
    crate::platform::perms::file_mode(&path),
    Some(eukhe_types::platform::access::PRIVATE_FILE_MODE),
    "the fresh log is tightened despite a loose predecessor"
  );
  let _ = std::fs::remove_dir_all(&root);
}
