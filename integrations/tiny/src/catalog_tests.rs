use super::*;

const TEST_SOURCE: Source = Source {
  repo: "test/repo",
  repo_kind: RepoKind::Model,
  revision: "0000000000000000000000000000000000000000",
};

static TEST_FILES: &[ModelFile] = &[
  TEST_SOURCE.file("a.json", 2, "unused"),
  TEST_SOURCE.file("onnx/b.onnx", 3, "unused"),
];

static TEST_MODEL: CatalogModel = CatalogModel {
  id: "test-model",
  title: "Test model",
  kind: ModelKind::SpeechToText,
  roles: &[Role::Dictation],
  files: TEST_FILES,
};

#[test]
fn install_state_reports_missing_partial_and_installed() {
  let temp = tempfile::tempdir().unwrap();
  let home = TinyHome::under(temp.path());
  let dir = home.model_dir(TEST_MODEL.id);

  assert_eq!(install_state(&home, &TEST_MODEL), InstallState::Missing);

  std::fs::create_dir_all(dir.join("onnx")).unwrap();
  std::fs::write(dir.join("onnx/b.onnx"), b"toolong").unwrap();
  assert_eq!(
    install_state(&home, &TEST_MODEL),
    InstallState::Partial {
      missing: vec!["a.json"],
      wrong_size: vec!["onnx/b.onnx"],
    }
  );
  assert!(!installed(&home, &TEST_MODEL));

  std::fs::write(dir.join("a.json"), b"{}").unwrap();
  std::fs::write(dir.join("onnx/b.onnx"), b"abc").unwrap();
  assert_eq!(install_state(&home, &TEST_MODEL), InstallState::Installed);
  assert!(installed(&home, &TEST_MODEL));
}
#[test]
fn files_state_keeps_file_order_and_classifies_directories_as_missing() {
  let temp = tempfile::tempdir().unwrap();
  let dir = temp.path();
  std::fs::create_dir(dir.join("a.json")).unwrap();
  std::fs::create_dir(dir.join("onnx")).unwrap();
  std::fs::write(dir.join("onnx/b.onnx"), b"longer").unwrap();

  assert_eq!(
    files_state(dir, TEST_FILES),
    InstallState::Partial {
      missing: vec!["a.json"],
      wrong_size: vec!["onnx/b.onnx"],
    }
  );
}
