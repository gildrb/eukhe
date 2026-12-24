mod capture;
mod input;
mod keymap;
mod monitor;
mod roster;

use std::path::Path;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::errors::{ConnectError, ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::xproto::{
  self, AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
  InputFocus, MapState, StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::CURRENT_TIME;

use crate::control::Token;
use crate::error::{Detail, Error, Refusal, Unverified, WindowError};
use crate::geometry::GlobalRect;
use crate::types::{Focus, Pid, Support, Window, WindowId};

use input::Pair;
pub(crate) use monitor::{EscapeMonitor, UserInputMonitor};
pub(crate) use roster::window_roster;

x11rb::atom_manager! {
    pub(super) Atoms: AtomsCookie {
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_TOOLBAR,
        _NET_WM_WINDOW_TYPE_MENU,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_WM_WINDOW_TYPE_COMBO,
        _NET_WM_WINDOW_TYPE_DND,
        _NET_WM_WINDOW_OPACITY,
        _GTK_FRAME_EXTENTS,
        WM_STATE,
        UTF8_STRING,
        AT_SPI_BUS,
        XTEST_DEVICE: b"XTEST Device",
    }
}

const TREE_WALK_LIMIT: usize = 32;
const ACTIVATION_BUDGET: Duration = Duration::from_millis(1500);
const FOCUS_POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct XWindow(pub(super) xproto::Window);

impl XWindow {
  pub(super) fn of(id: &WindowId) -> Result<Self, WindowError> {
    id.as_str()
      .parse()
      .map(Self)
      .map_err(|_| WindowError::NotFound(id.clone()))
  }

  fn id(self) -> WindowId {
    WindowId::new(&self.0.to_string())
  }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum XError {
  #[error("cannot connect to the X server: {0}")]
  Connect(#[from] ConnectError),
  #[error("the X connection failed: {0}")]
  Connection(#[from] ConnectionError),
  #[error("an X request failed: {0}")]
  Reply(#[from] ReplyError),
  #[error("an X request failed: {0}")]
  ReplyOrId(#[from] ReplyOrIdError),
  #[error("the X server names no screen for this display")]
  NoScreen,
  #[error("the X server did not create the virtual input device pair")]
  NoPair,
}

pub(super) fn platform_refusal(detail: impl Into<Detail>) -> Error {
  Error::Refused(Refusal::Platform {
    detail: detail.into(),
  })
}

pub(super) fn input_failed(detail: impl Into<Detail>) -> Error {
  Error::Unverified(Unverified::InputFailed {
    detail: detail.into(),
  })
}

fn ax_refusal(detail: &'static str) -> Error {
  Error::Refused(Refusal::Ax {
    detail: detail.into(),
  })
}

impl From<XError> for Error {
  fn from(error: XError) -> Self {
    refused(&error)
  }
}

pub(super) fn landed(error: &XError) -> Error {
  input_failed(error.to_string())
}

pub(super) fn refused(error: &XError) -> Error {
  platform_refusal(error.to_string())
}

#[derive(Clone, Copy)]
pub(super) struct Extensions {
  pub(super) xtest: Support,
  pub(super) xinput: Support,
  pub(super) composite: Support,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
  Normal,
  Dialog,
  Utility,
  Toolbar,
  Splash,
  Menu,
  Tooltip,
  Notification,
  Dock,
  Desktop,
  DragIcon,
}

impl Kind {
  fn listed(self) -> bool {
    match self {
      Self::Normal | Self::Dialog | Self::Utility | Self::Toolbar | Self::Splash => true,
      Self::Menu
      | Self::Tooltip
      | Self::Notification
      | Self::Dock
      | Self::Desktop
      | Self::DragIcon => false,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TopLevel {
  frame: XWindow,
  client: XWindow,
}

pub(super) struct X11 {
  conn: RustConnection,
  root: xproto::Window,
  atoms: Atoms,
  extensions: Extensions,
  pair: Pair,
}

pub(super) fn connect_root() -> Result<(RustConnection, xproto::Window), XError> {
  let (conn, screen) = RustConnection::connect(None)?;
  let root = conn
    .setup()
    .roots
    .get(screen)
    .map(|screen| screen.root)
    .ok_or(XError::NoScreen)?;
  Ok((conn, root))
}

impl X11 {
  pub(super) fn open() -> Result<Self, XError> {
    let (conn, root) = connect_root()?;
    let atoms = Atoms::new(&conn)?.reply()?;
    let extensions = Extensions {
      xtest: present(&conn, x11rb::protocol::xtest::X11_EXTENSION_NAME)?,
      xinput: present_with(
        &conn,
        x11rb::protocol::xinput::X11_EXTENSION_NAME,
        input::xi2,
      )?,
      composite: present_with(
        &conn,
        x11rb::protocol::composite::X11_EXTENSION_NAME,
        capture::composite,
      )?,
    };
    Ok(Self {
      conn,
      root,
      atoms,
      extensions,
      pair: Pair::Unprobed,
    })
  }

  pub(super) fn extensions(&self) -> Extensions {
    self.extensions
  }

  pub(super) fn atspi_address(&self) -> Option<String> {
    let reply = self.optional_property(
      self.root,
      self.atoms.AT_SPI_BUS,
      AtomEnum::STRING.into(),
      1024,
    )?;
    String::from_utf8(reply.value)
      .ok()
      .filter(|address| !address.is_empty())
  }

  fn property(
    &self,
    window: xproto::Window,
    property: xproto::Atom,
    type_: xproto::Atom,
    longs: u32,
  ) -> Result<Option<xproto::GetPropertyReply>, XError> {
    let reply = self
      .conn
      .get_property(false, window, property, type_, 0, longs)?
      .reply()?;
    Ok((reply.type_ != x11rb::NONE).then_some(reply))
  }

  fn optional_property(
    &self,
    window: xproto::Window,
    property: xproto::Atom,
    type_: xproto::Atom,
    longs: u32,
  ) -> Option<xproto::GetPropertyReply> {
    self
      .property(window, property, type_, longs)
      .unwrap_or_default()
  }

  fn cardinals(
    &self,
    window: xproto::Window,
    property: xproto::Atom,
    count: u32,
  ) -> Option<Vec<u32>> {
    let reply = self.optional_property(window, property, AtomEnum::CARDINAL.into(), count)?;
    let values = reply.value32()?.collect();
    Some(values)
  }

  fn cardinal(&self, window: xproto::Window, property: xproto::Atom) -> Option<u32> {
    self.cardinals(window, property, 1)?.first().copied()
  }

  fn window_property(
    &self,
    window: xproto::Window,
    property: xproto::Atom,
  ) -> Option<xproto::Window> {
    let reply = self.optional_property(window, property, AtomEnum::WINDOW.into(), 1)?;
    let first = reply.value32()?.next();
    first.filter(|id| *id != x11rb::NONE)
  }

  fn has(&self, window: xproto::Window, property: xproto::Atom) -> bool {
    self
      .property(window, property, AtomEnum::ANY.into(), 0)
      .is_ok_and(|reply| reply.is_some())
  }

  fn managed(&self) -> bool {
    self
      .window_property(self.root, self.atoms._NET_SUPPORTING_WM_CHECK)
      .is_some()
  }

  fn pid(&self, window: XWindow) -> Option<Pid> {
    self.cardinal(window.0, self.atoms._NET_WM_PID).map(Pid)
  }

  fn title(&self, window: XWindow) -> String {
    let utf8 = self.optional_property(
      window.0,
      self.atoms._NET_WM_NAME,
      self.atoms.UTF8_STRING,
      1024,
    );
    if let Some(reply) = utf8 {
      return String::from_utf8_lossy(&reply.value).into_owned();
    }
    match self.property(
      window.0,
      AtomEnum::WM_NAME.into(),
      AtomEnum::ANY.into(),
      1024,
    ) {
      Ok(Some(reply)) if reply.type_ == u32::from(AtomEnum::STRING) => {
        reply.value.iter().map(|byte| char::from(*byte)).collect()
      }
      Ok(Some(reply)) => String::from_utf8_lossy(&reply.value).into_owned(),
      Ok(None) | Err(_) => String::new(),
    }
  }

  fn app(&self, window: XWindow, pid: Option<Pid>) -> String {
    let class = self
      .optional_property(
        window.0,
        AtomEnum::WM_CLASS.into(),
        AtomEnum::STRING.into(),
        256,
      )
      .and_then(|reply| wm_class(&reply.value).map(str::to_owned));
    class
      .or_else(|| pid.and_then(|pid| std::fs::read_to_string(format!("/proc/{}/comm", pid.0)).ok()))
      .map_or_default(|name| name.trim().to_owned())
  }

  fn kind(&self, window: XWindow) -> Kind {
    let atoms = &self.atoms;
    let Some(types) = self.optional_property(
      window.0,
      atoms._NET_WM_WINDOW_TYPE,
      AtomEnum::ATOM.into(),
      16,
    ) else {
      return Kind::Normal;
    };
    let table = [
      (atoms._NET_WM_WINDOW_TYPE_DESKTOP, Kind::Desktop),
      (atoms._NET_WM_WINDOW_TYPE_DOCK, Kind::Dock),
      (atoms._NET_WM_WINDOW_TYPE_TOOLBAR, Kind::Toolbar),
      (atoms._NET_WM_WINDOW_TYPE_MENU, Kind::Menu),
      (atoms._NET_WM_WINDOW_TYPE_UTILITY, Kind::Utility),
      (atoms._NET_WM_WINDOW_TYPE_SPLASH, Kind::Splash),
      (atoms._NET_WM_WINDOW_TYPE_DIALOG, Kind::Dialog),
      (atoms._NET_WM_WINDOW_TYPE_DROPDOWN_MENU, Kind::Menu),
      (atoms._NET_WM_WINDOW_TYPE_POPUP_MENU, Kind::Menu),
      (atoms._NET_WM_WINDOW_TYPE_TOOLTIP, Kind::Tooltip),
      (atoms._NET_WM_WINDOW_TYPE_NOTIFICATION, Kind::Notification),
      (atoms._NET_WM_WINDOW_TYPE_COMBO, Kind::Menu),
      (atoms._NET_WM_WINDOW_TYPE_DND, Kind::DragIcon),
    ];
    let kind = types
      .value32()
      .into_iter()
      .flatten()
      .find_map(|atom| {
        table
          .iter()
          .find(|(known, _)| *known == atom)
          .map(|(_, kind)| *kind)
      })
      .unwrap_or(Kind::Normal);
    kind
  }

  pub(super) fn placed(&self, window: XWindow) -> Result<GlobalRect, XError> {
    let geometry = self.conn.get_geometry(window.0)?.reply()?;
    let origin = self
      .conn
      .translate_coordinates(window.0, self.root, 0, 0)?
      .reply()?;
    let [left, right, top, bottom] = self
      .cardinals(window.0, self.atoms._GTK_FRAME_EXTENTS, 4)
      .and_then(|extents| <[u32; 4]>::try_from(extents).ok())
      .filter(|[left, right, top, bottom]| {
        left + right < u32::from(geometry.width) && top + bottom < u32::from(geometry.height)
      })
      .unwrap_or([0; 4]);
    Ok(GlobalRect {
      x: i32::from(origin.dst_x) + i32::try_from(left).unwrap_or(0),
      y: i32::from(origin.dst_y) + i32::try_from(top).unwrap_or(0),
      width: u32::from(geometry.width) - left - right,
      height: u32::from(geometry.height) - top - bottom,
    })
  }

  fn client_of(&self, frame: XWindow) -> XWindow {
    if self.has(frame.0, self.atoms.WM_STATE) {
      return frame;
    }
    let mut pending = vec![(frame.0, 0usize)];
    while let Some((window, depth)) = pending.pop() {
      let Ok(tree) = self
        .conn
        .query_tree(window)
        .map_err(XError::from)
        .and_then(|cookie| Ok(cookie.reply()?))
      else {
        continue;
      };
      for child in tree.children {
        if self.has(child, self.atoms.WM_STATE) {
          return XWindow(child);
        }
        if depth < 2 {
          pending.push((child, depth + 1));
        }
      }
    }
    frame
  }

  fn frame_of(&self, window: XWindow) -> XWindow {
    let mut current = window.0;
    for _ in 0..TREE_WALK_LIMIT {
      let Some(parent) = self.parent(current) else {
        break;
      };
      if parent == self.root {
        return XWindow(current);
      }
      current = parent;
    }
    window
  }

  fn parent(&self, window: xproto::Window) -> Option<xproto::Window> {
    let tree = self.conn.query_tree(window).ok()?.reply().ok()?;
    (tree.parent != x11rb::NONE).then_some(tree.parent)
  }

  pub(super) fn is_within(&self, inner: xproto::Window, outer: XWindow) -> bool {
    let mut current = inner;
    for _ in 0..TREE_WALK_LIMIT {
      if current == outer.0 {
        return true;
      }
      match self.parent(current) {
        Some(parent) if parent != self.root => current = parent,
        Some(_) | None => return false,
      }
    }
    false
  }

  fn toplevels(&self) -> Result<Vec<TopLevel>, XError> {
    let stacking = self
      .property(
        self.root,
        self.atoms._NET_CLIENT_LIST_STACKING,
        AtomEnum::WINDOW.into(),
        4096,
      )?
      .and_then(|reply| reply.value32().map(Iterator::collect::<Vec<_>>));
    if let Some(clients) = stacking.filter(|clients| !clients.is_empty()) {
      return Ok(
        clients
          .into_iter()
          .rev()
          .map(|client| TopLevel {
            frame: self.frame_of(XWindow(client)),
            client: XWindow(client),
          })
          .collect(),
      );
    }
    let tree = self.conn.query_tree(self.root)?.reply()?;
    Ok(
      tree
        .children
        .into_iter()
        .rev()
        .map(|frame| TopLevel {
          frame: XWindow(frame),
          client: self.client_of(XWindow(frame)),
        })
        .collect(),
    )
  }

  fn focused(&self) -> Option<xproto::Window> {
    if self.managed() {
      if let Some(active) = self.window_property(self.root, self.atoms._NET_ACTIVE_WINDOW) {
        return Some(active);
      }
    }
    let focus = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
    (focus > 1).then_some(focus)
  }

  pub(super) fn windows(&self) -> Result<Vec<Window>, XError> {
    let focused = self.focused();
    Ok(
      self
        .toplevels()?
        .into_iter()
        .filter_map(|top| self.describe(top, focused))
        .collect(),
    )
  }

  fn describe(&self, top: TopLevel, focused: Option<xproto::Window>) -> Option<Window> {
    let attributes = self
      .conn
      .get_window_attributes(top.client.0)
      .ok()?
      .reply()
      .ok()?;
    if attributes.map_state != MapState::VIEWABLE
      || attributes.class == WindowClass::INPUT_ONLY
      || attributes.override_redirect
      || !self.kind(top.client).listed()
    {
      return None;
    }
    let placed = self.placed(top.client).ok()?;
    if placed.width < 2 || placed.height < 2 {
      return None;
    }
    let pid = self.pid(top.client);
    Some(Window {
      id: top.client.id(),
      title: self.title(top.client),
      app: self.app(top.client, pid),
      pid,
      bounds: placed,
      focus: match focused {
        Some(focus) if self.is_within(focus, top.client) => Focus::Focused,
        Some(_) | None => Focus::Unfocused,
      },
    })
  }

  pub(super) fn window_of(&self, pid: Pid, title: &str) -> Result<Window, Error> {
    let mut matches = self
      .windows()?
      .into_iter()
      .filter(|window| window.pid == Some(pid) && window.title == title);
    match (matches.next(), matches.next()) {
      (Some(window), None) => Ok(window),
      (None, _) => Err(ax_refusal("the element's frame has no matching X window")),
      (Some(_), Some(_)) => Err(ax_refusal(
        "the element's frame matches several X windows; refusing ambiguous input",
      )),
    }
  }

  fn shown_at(&self, x: i16, y: i16) -> Result<Option<XWindow>, XError> {
    let tree = self.conn.query_tree(self.root)?.reply()?;
    for child in tree.children.into_iter().rev() {
      let Ok(attributes) = self.conn.get_window_attributes(child)?.reply() else {
        continue;
      };
      if attributes.map_state != MapState::VIEWABLE || attributes.class == WindowClass::INPUT_ONLY {
        continue;
      }
      let Ok(geometry) = self.conn.get_geometry(child)?.reply() else {
        continue;
      };
      let border = i32::from(geometry.border_width) * 2;
      let inside = |at: i16, start: i16, size: u16| {
        let offset = i32::from(at) - i32::from(start);
        offset >= 0 && offset < i32::from(size) + border
      };
      if inside(x, geometry.x, geometry.width) && inside(y, geometry.y, geometry.height) {
        return Ok(Some(XWindow(child)));
      }
    }
    Ok(None)
  }

  fn focus_within(&self, window: XWindow) -> bool {
    self
      .conn
      .get_input_focus()
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .is_some_and(|reply| self.is_within(reply.focus, window))
  }

  fn request_activation(
    &self,
    window: xproto::Window,
    current: xproto::Window,
  ) -> Result<(), ConnectionError> {
    let event = ClientMessageEvent::new(
      32,
      window,
      self.atoms._NET_ACTIVE_WINDOW,
      [2, CURRENT_TIME, current, 0, 0],
    );
    self
      .conn
      .send_event(
        false,
        self.root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
      )
      .map(|_| ())
  }

  fn activate(&self, window: XWindow, token: &Token) -> Result<(), Error> {
    if self.focus_within(window) {
      return Ok(());
    }
    let request = if self.managed() {
      let active = self
        .window_property(self.root, self.atoms._NET_ACTIVE_WINDOW)
        .unwrap_or(x11rb::NONE);
      self.request_activation(window.0, active)
    } else {
      self
        .conn
        .configure_window(
          self.frame_of(window).0,
          &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )
        .and_then(|_| {
          self
            .conn
            .set_input_focus(InputFocus::PARENT, window.0, CURRENT_TIME)
        })
        .map(|_| ())
    };
    request
      .and_then(|()| self.conn.flush())
      .map_err(|error| Error::from(XError::from(error)))?;
    let deadline = Instant::now() + ACTIVATION_BUDGET;
    while Instant::now() < deadline {
      if self.focus_within(window) {
        return Ok(());
      }
      token.wait(FOCUS_POLL)?;
    }
    Err(platform_refusal(format!(
      "window {} did not take the keyboard focus within {} ms (it may be minimized, on \
             another workspace or behind a modal dialog)",
      window.0,
      ACTIVATION_BUDGET.as_millis()
    )))
  }

  fn user_state(&self) -> Result<UserState, XError> {
    let focus = self.conn.get_input_focus()?.reply()?;
    let pointer = self.conn.query_pointer(self.root)?.reply()?;
    Ok(UserState {
      active: self
        .managed()
        .then(|| self.window_property(self.root, self.atoms._NET_ACTIVE_WINDOW))
        .flatten(),
      focus: focus.focus,
      revert: focus.revert_to,
      pointer: (pointer.root_x, pointer.root_y),
    })
  }

  fn hand_back(&self, user: &UserState, target: XWindow, moved_to: Option<(i16, i16)>) {
    if self.focus_within(target) {
      match user.active.filter(|active| *active != target.0) {
        Some(active) => {
          self.request_activation(active, target.0).ok();
        }
        None if user.focus > 1 => {
          self
            .conn
            .set_input_focus(user.revert, user.focus, CURRENT_TIME)
            .ok();
        }
        None => {}
      }
    }
    let pointer_now = self
      .conn
      .query_pointer(self.root)
      .ok()
      .and_then(|cookie| cookie.reply().ok())
      .map(|reply| (reply.root_x, reply.root_y));
    if let Some(moved_to) = moved_to.filter(|moved| pointer_now == Some(*moved)) {
      let (x, y) = user.pointer;
      if moved_to != user.pointer {
        self
          .conn
          .warp_pointer(x11rb::NONE, self.root, 0, 0, 0, 0, x, y)
          .ok();
      }
    }
    self.conn.flush().ok();
  }
}

struct UserState {
  active: Option<xproto::Window>,
  focus: xproto::Window,
  revert: InputFocus,
  pointer: (i16, i16),
}

fn present(conn: &RustConnection, name: &'static str) -> Result<Support, XError> {
  Ok(
    match x11rb::connection::RequestConnection::extension_information(conn, name)? {
      Some(_) => Support::Supported,
      None => Support::Unsupported,
    },
  )
}

fn present_with(
  conn: &RustConnection,
  name: &'static str,
  probe: impl FnOnce(&RustConnection) -> Result<Support, XError>,
) -> Result<Support, XError> {
  match present(conn, name)? {
    Support::Supported => probe(conn),
    Support::Unsupported => Ok(Support::Unsupported),
  }
}

fn wm_class(value: &[u8]) -> Option<&str> {
  let mut parts = value.split(|byte| *byte == 0);
  let instance = parts.next()?;
  let class = parts
    .next()
    .filter(|class| !class.is_empty())
    .unwrap_or(instance);
  std::str::from_utf8(class)
    .ok()
    .filter(|class| !class.is_empty())
}

const APP_WINDOW_WAIT: Duration = Duration::from_secs(5);

pub(in crate::linux) fn activate_process(
  pid: Option<Pid>,
  executable: Option<&Path>,
) -> Result<Window, Error> {
  let x = X11::open()?;
  let token = crate::control::CancelSource::default().token();
  let deadline = Instant::now() + APP_WINDOW_WAIT;
  let runs = |window: &Window| {
    window.pid.is_some_and(|owner| {
      Some(owner) == pid
        || executable.is_some_and(|executable| {
          std::fs::read_link(format!("/proc/{}/exe", owner.0)).is_ok_and(|path| path == executable)
        })
    })
  };
  loop {
    if let Some(window) = x.windows()?.into_iter().find(runs) {
      x.activate(XWindow::of(&window.id)?, &token)?;
      return Ok(window);
    }
    if Instant::now() >= deadline {
      return Err(platform_refusal(
        "the application runs, but no window of its process appeared within 5 s; \
                 wrappers and sandboxes may hide it",
      ));
    }
    token.wait(FOCUS_POLL)?;
  }
}

#[cfg(test)]
mod tests {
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
}
