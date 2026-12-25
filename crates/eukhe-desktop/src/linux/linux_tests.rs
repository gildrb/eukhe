use super::*;

#[test]
fn only_a_wayland_display_is_refused_and_xwayland_is_driven() {
  let some = Some(OsStr::new(":0"));
  let wayland = Some(OsStr::new("wayland-0"));
  assert_eq!(server(some, None), Server::X11);
  assert_eq!(server(some, wayland), Server::X11);
  assert_eq!(server(None, wayland), Server::WaylandOnly);
  assert_eq!(server(Some(OsStr::new("")), wayland), Server::WaylandOnly);
  assert_eq!(server(None, None), Server::Absent);
}
