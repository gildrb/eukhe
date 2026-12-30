use std::fs::File;
use std::path::Path;

pub(super) struct FixtureHome {
  _owner: File,
  dir: tempfile::TempDir,
}

impl FixtureHome {
  pub(super) fn new(prefix: &str) -> Self {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt as _;
      builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.prefix(prefix).tempdir().expect("private test home");
    // TempDir itself holds no fd. Keep a visible, locked owner even between child processes.
    let owner = File::create_new(dir.path().join(".fixture-owner")).expect("create fixture lease");
    owner.lock().expect("lock fixture lease");
    Self { dir, _owner: owner }
  }

  pub(super) fn path(&self) -> &Path {
    self.dir.path()
  }
}
