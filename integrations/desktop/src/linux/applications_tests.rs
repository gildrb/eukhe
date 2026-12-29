use super::*;

#[test]
fn exec_splits_quotes_and_drops_file_codes() {
  let path = Path::new("/usr/share/applications/x.desktop");
  assert_eq!(
    exec_argv(r#"gedit --new-window "a b" %U"#, "Gedit", None, path),
    Ok(vec![
      "gedit".to_owned(),
      "--new-window".to_owned(),
      "a b".to_owned()
    ])
  );
  assert_eq!(
    exec_argv("app %i --name=%c", "App", Some("app-icon"), path),
    Ok(vec![
      "app".to_owned(),
      "--icon".to_owned(),
      "app-icon".to_owned(),
      "--name=App".to_owned()
    ])
  );
  assert_eq!(
    exec_argv("app; rm -rf /", "App", None, path),
    Err(EntryError::Malformed("a reserved character outside quotes"))
  );
  assert_eq!(
    exec_argv("%f", "App", None, path),
    Err(EntryError::Malformed("a field code in the Exec executable"))
  );
}

#[test]
fn an_entry_parses_its_group_only() {
  let text = "[Desktop Entry]\nType=Application\nName=Fixture\nExec=/bin/true\nNoDisplay=true\n\
                    [Desktop Action new]\nName=Other\n";
  let entry = parse_entry(
    text,
    Path::new("/a/fixture.desktop"),
    "fixture.desktop".to_owned(),
  );
  assert!(entry.as_ref().is_ok_and(|entry| entry.name == "Fixture"
    && entry.kind == AppKind::Helper
    && entry.launch == Launch::Direct));
  let hidden = "[Desktop Entry]\nType=Application\nName=X\nHidden=true\n";
  assert_eq!(
    parse_entry(hidden, Path::new("/a/x.desktop"), String::new()),
    Err(EntryError::Hidden)
  );
}

#[test]
fn the_start_time_follows_the_last_parenthesis() {
  let stat = "42 (a b) c) S 1 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10";
  assert_eq!(start_time(stat), Some(StartTime(98_765)));
  assert_eq!(start_time("garbage"), None);
}
