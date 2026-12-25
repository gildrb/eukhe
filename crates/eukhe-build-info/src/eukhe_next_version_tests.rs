use super::workspace_version;

#[test]
fn the_workspace_version_is_read_from_cargo_toml() {
  let dir = std::env::temp_dir().join(format!("eukhe-next-version-{}", std::process::id()));
  std::fs::create_dir_all(&dir).unwrap();
  let manifest = dir.join("Cargo.toml");
  std::fs::write(
    &manifest,
    "[package]\nversion = \"9.9.9\"\n\n[workspace.package]\nversion = \"0.10.0\"\n",
  )
  .unwrap();
  let read = workspace_version(&manifest);
  std::fs::remove_dir_all(&dir).unwrap();
  assert_eq!(
    read.map_err(|error| error.to_string()),
    Ok("0.10.0".to_string())
  );
}
