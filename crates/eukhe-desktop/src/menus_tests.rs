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
fn a_miss_names_the_labels_on_offer() {
  let mut save = item("Save");
  save.availability = Availability::Disabled;
  let mut recent = item("Open Recent");
  recent.submenu = Submenu::Opens;
  let error =
    match_label(&[item("New"), item(""), save, recent], "Nope").map_err(|error| error.to_string());
  assert_eq!(
    error,
    Err(
      "menu item \"Nope\" was not found; this menu has \"New\", \"Save\" (disabled), \
                 \"Open Recent\" ▸; nothing was sent"
        .to_owned()
    )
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
