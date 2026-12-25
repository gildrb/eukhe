use super::*;

fn record(id: u32, pid: i32, title: &str, owner: &str) -> WindowRecord {
  WindowRecord {
    id,
    pid,
    layer: 0,
    alpha: 1.0,
    onscreen: true,
    sharing: Some(1),
    bounds: Rect {
      x: 10.4,
      y: -20.6,
      width: 300.0,
      height: 200.0,
    },
    title: title.to_owned(),
    owner: owner.to_owned(),
  }
}

#[test]
fn tiny_unnamed_unshared_and_offscreen_windows_stay_unlisted() {
  let mut tiny = record(1, 7, "a", "App");
  tiny.bounds.width = 10.0;
  let unnamed = record(2, 7, "", "");
  let indicator = record(3, 7, "StatusIndicator", "Window Server");
  let mut unshared = record(4, 7, "b", "App");
  unshared.sharing = Some(0);
  let mut hidden = record(5, 7, "c", "App");
  hidden.onscreen = false;
  for record in [&tiny, &unnamed, &indicator, &unshared, &hidden] {
    assert_eq!(listed(record, CaptureGrant::Granted), None, "{record:?}");
  }
  // Without capture every window reads unshared, so sharing says nothing.
  assert!(listed(&unshared, CaptureGrant::Denied).is_some());
  assert_eq!(
    listed(&record(6, 7, "d", "App"), CaptureGrant::Granted),
    Some(GlobalRect {
      x: 10,
      y: -21,
      width: 300,
      height: 200
    })
  );
}

#[test]
fn the_front_apps_focused_window_holds_focus_else_its_frontmost() {
  let records = || {
    vec![
      record(1, 5, "other", "Other"),
      record(2, 7, "back", "App"),
      record(3, 7, "front", "App"),
    ]
  };
  let focused = |ax: Option<u32>| -> Vec<u32> {
    windows(records(), CaptureGrant::Granted, Some(7), ax)
      .iter()
      .filter(|window| window.focus == Focus::Focused)
      .filter_map(server_id)
      .collect()
  };
  assert_eq!(focused(Some(3)), [3]);
  assert_eq!(focused(None), [2]);
  // A focused window the list leaves out marks nothing.
  assert_eq!(focused(Some(9)), Vec::<u32>::new());
}

#[test]
fn the_roster_keeps_unlisted_windows_and_marks_them() {
  let mut menu = record(4, 7, "", "");
  menu.layer = 101;
  let rows = roster(vec![record(1, 7, "a", "App"), menu], CaptureGrant::Granted);
  let marks: Vec<(i32, Listing)> = rows.iter().map(|row| (row.layer, row.listing)).collect();
  assert_eq!(marks, [(0, Listing::Listed), (101, Listing::Unlisted)]);
}
