use super::*;

#[test]
fn the_class_names_the_app_and_the_instance_stands_in() {
  assert_eq!(wm_class(b"gedit\0Gedit\0"), Some("Gedit"));
  assert_eq!(wm_class(b"xterm\0"), Some("xterm"));
  assert_eq!(wm_class(b""), None);
}

#[test]
fn window_ids_parse_back_or_name_the_missing_window() {
  assert_eq!(
    XWindow::of(&WindowId::new("4194307")),
    Ok(XWindow(4_194_307))
  );
  let bad = WindowId::new("atspi:1");
  assert_eq!(XWindow::of(&bad), Err(WindowError::NotFound(bad)));
}

#[test]
fn only_working_windows_are_listed() {
  assert!(Kind::Dialog.listed());
  assert!(!Kind::Menu.listed());
  assert!(!Kind::Dock.listed());
}
