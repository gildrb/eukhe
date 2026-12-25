use super::*;

#[test]
fn resolves_home_relative_and_absolute() {
  let cwd = Path::new("/work");
  let home = Some(Path::new("/home/u"));
  assert_eq!(
    [
      resolve(cwd, home, "~/a.rs"),
      resolve(cwd, home, "src/a.rs"),
      resolve(cwd, home, "/etc/x"),
      resolve(cwd, None, "~/a.rs"),
    ],
    [
      PathBuf::from("/home/u/a.rs"),
      PathBuf::from("/work/src/a.rs"),
      PathBuf::from("/etc/x"),
      PathBuf::from("/work/~/a.rs"),
    ]
  );
}
