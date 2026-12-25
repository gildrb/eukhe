use super::*;

#[test]
fn a_live_image_runs_from_its_own_path() {
  assert_eq!(
    worker_image_for(Path::new("/opt/eukhe/bin/eukhe")),
    WorkerImage {
      program: PathBuf::from("/opt/eukhe/bin/eukhe"),
      arg0: None,
    }
  );
}

#[cfg(target_os = "linux")]
#[test]
fn a_replaced_image_runs_from_proc_self_exe() {
  assert_eq!(
    worker_image_for(Path::new("/repo/target/debug/eukhe (deleted)")),
    WorkerImage {
      program: PathBuf::from("/proc/self/exe"),
      arg0: Some(OsString::from("/repo/target/debug/eukhe")),
    }
  );
}
