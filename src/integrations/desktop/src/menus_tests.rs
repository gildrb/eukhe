use super::*;

fn item(title: &str) -> MenuItem {
  MenuItem {
    title: title.to_owned(),
    path: vec![title.to_owned()],
    availability: Availability::Enabled,
    check: Check::Unchecked,
    submenu: Submenu::Leaf,
    shortcut: None,
  }
}

#[test]
fn exact_labels_win_before_ellipsis_normalization() {
  assert_eq!(match_label(&[item("Open…"), item("Open")], "OPEN"), Ok(1));
  assert_eq!(match_label(&[item("Open…")], "open..."), Ok(0));
  assert_eq!(
    match_label(&[item("Save…"), item("Save...")], "save"),
    Err(MenuError::Ambiguous {
      label: "save".to_owned(),
      tier: Tier::Normalized
    })
  );
}

#[test]
fn paths_are_checked_at_the_edge() {
  assert_eq!(MenuPath::try_from(Vec::new()), Err(MenuError::PathLength));
  assert_eq!(
    MenuPath::try_from(vec!["File".to_owned(), " ".to_owned()]),
    Err(MenuError::BlankLabel)
  );
  assert!(serde_json::from_str::<MenuPath>("[\"File\",\"Export…\"]").is_ok());
}
