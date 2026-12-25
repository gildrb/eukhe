use super::*;

/// The loaded view is the saved one, and an unsaved chat has none.
#[test]
fn a_saved_view_loads_back_unchanged() {
  let dir = tempfile::tempdir().unwrap();
  let parts = vec![
    Part { l: 3, i: 0 },
    Part { l: 1, i: 4 },
    Part { l: 0, i: 10 },
  ];
  let before = load_view(dir.path()).unwrap();
  save_view(dir.path(), &parts).unwrap();
  assert_eq!(
    (
      before,
      load_view(dir.path()).unwrap(),
      fs::read_to_string(dir.path().join(VIEW_FILE)).unwrap(),
      dir.path().join(format!(".{VIEW_FILE}.tmp")).exists()
    ),
    (None, Some(parts), "[[3,0],[1,4],[0,10]]".to_string(), false)
  );
}
