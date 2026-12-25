use super::*;

fn window(id: &str, app: &str, title: &str) -> Window {
  Window {
    id: WindowId::new(id),
    title: title.to_owned(),
    app: app.to_owned(),
    pid: Some(Pid(1)),
    bounds: GlobalRect {
      x: 0,
      y: 0,
      width: 100,
      height: 100,
    },
    focus: Focus::Unfocused,
  }
}

#[test]
fn a_filter_names_one_window_or_lists_the_candidates() {
  let windows = || {
    vec![
      window("1", "TextEdit", "Notes.txt"),
      window("2", "TextEdit", "Todo.txt"),
      window("3", "Safari", "Start"),
    ]
  };
  let filter = |app: &str, title: Option<&str>| {
    WindowSelector::Filter(WindowFilter {
      app: Some(app.to_owned()),
      title: title.map(str::to_owned),
    })
  };
  assert_eq!(
    filter("safari", None).resolve(windows()),
    Ok(window("3", "Safari", "Start"))
  );
  assert_eq!(
    filter("textedit", Some("TODO")).resolve(windows()),
    Ok(window("2", "TextEdit", "Todo.txt"))
  );
  assert_eq!(
    filter("textedit", None).resolve(windows()),
    Err(WindowError::Ambiguous {
      candidates: vec![
        WindowSummary::from(window("1", "TextEdit", "Notes.txt")),
        WindowSummary::from(window("2", "TextEdit", "Todo.txt")),
      ]
    })
  );
  assert_eq!(
    WindowSelector::Id(WindowId::new("9")).resolve(windows()),
    Err(WindowError::NotFound(WindowId::new("9")))
  );
}
