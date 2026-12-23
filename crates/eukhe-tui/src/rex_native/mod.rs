//! Rex-native Eukhe surfaces: the running chat stays in the launching pane,
//! and the session sidebar and every panel open in real Rex splits and
//! floating layers, each rendered by a helper terminal process.
//!
//! The control connection is a WebSocket on the Rex server's Unix socket
//! (the same protocol apps use). The sidebar is created once with
//! `session.new_split`; a panel opens a floating layer with
//! `session.new_layer` and closes it when the panel closes. Helper panes
//! connect back over a local Unix socket, receive ANSI frames and send
//! key and paste events into the interactive loop.

mod frame;
mod helper;
mod sidebar;
mod ws;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::interactive::UiInput;
use crate::view::AgentView;

/// The hidden argument that makes `eukhe` a Rex pane helper.
pub const PANE_ARG: &str = "__eukhe-rex-pane";

/// Whether this process runs inside a Rex pane.
pub(crate) fn in_rex() -> bool {
  std::env::var_os("REX_BLOCK").is_some()
}

/// Run the pane helper when `args` ask for it.
pub fn run_helper_if_requested(args: &[String]) -> Option<i32> {
  if args.first().map(String::as_str) != Some(PANE_ARG) {
    return None;
  }
  let sock = args.get(1)?;
  let token = args.get(2)?;
  Some(helper::run(sock, token))
}

const SIDEBAR_TOKEN: &str = "sidebar";
const SIDEBAR_RATIO: f64 = 0.72;
const SIDEBAR_START_COLUMNS: u16 = 36;

struct Sidebar {
  size: Option<(u16, u16)>,
  writer: Option<std::sync::mpsc::Sender<String>>,
  block_id: Option<String>,
  last_frame: Option<String>,
  closed: bool,
}

struct Overlay {
  token: String,
  size: Option<(u16, u16)>,
  requested_size: (u16, u16),
  writer: Option<std::sync::mpsc::Sender<String>>,
  layer_id: Option<String>,
  last_frame: Option<String>,
}

struct State {
  session_id: String,
  main_block: String,
  exe: String,
  sock: String,
  ui_tx: UnboundedSender<UiInput>,
  requests: std::sync::mpsc::Sender<ControlRequest>,
  sidebar: Sidebar,
  sidebar_requested: bool,
  overlay: Option<Overlay>,
  overlay_generation: u64,
  overlay_failed: bool,
  stopped: Arc<AtomicBool>,
}

impl State {
  fn poke(&self) {
    let _ = self.ui_tx.send(UiInput::RexPoke);
  }

  /// Put keyboard focus back on the chat block after a floating panel
  /// closes or a split is created beside it.
  fn focus_main(&self) {
    self.request(
      "session.focus_block",
      json!({"session_id": self.session_id, "block_id": self.main_block}),
      Reply::Ignore,
    );
  }

  fn request(&self, method: &'static str, payload: Value, reply: Reply) {
    let _ = self.requests.send(ControlRequest {
      method,
      payload,
      reply,
    });
  }

  fn request_sidebar_split(&mut self, rows: u16) {
    let layout = terminal_layout(
      &self.exe,
      &self.sock,
      SIDEBAR_TOKEN,
      "eukhe context",
      SIDEBAR_START_COLUMNS,
      rows.max(4),
    );
    self.request(
      "session.new_split",
      json!({
        "session_id": self.session_id,
        "anchor_id": self.main_block,
        "direction": "horizontal",
        "side": "after",
        "ratio": SIDEBAR_RATIO,
        "layout": layout,
      }),
      Reply::Sidebar,
    );
    self.sidebar_requested = true;
  }

  fn create_overlay(&mut self, size: (u16, u16), bounds: [f64; 4]) {
    let token = format!("overlay-{}", self.overlay_generation);
    self.overlay_generation += 1;
    let layout = terminal_layout(&self.exe, &self.sock, &token, "eukhe", size.0, size.1);
    self.request(
      "session.new_layer",
      json!({
        "session_id": self.session_id,
        "bounds": bounds,
        "focus": true,
        "layout": layout,
      }),
      Reply::Overlay {
        token: token.clone(),
      },
    );
    self.overlay = Some(Overlay {
      token,
      size: None,
      requested_size: size,
      writer: None,
      layer_id: None,
      last_frame: None,
    });
  }

  fn close_overlay(&mut self) {
    let Some(overlay) = self.overlay.take() else {
      return;
    };
    if let Some(layer_id) = overlay.layer_id {
      self.request(
        "session.close_layer",
        json!({"session_id": self.session_id, "layer_id": layer_id}),
        Reply::Ignore,
      );
    }
    self.focus_main();
  }
}

struct ControlRequest {
  method: &'static str,
  payload: Value,
  reply: Reply,
}

#[derive(Clone)]
enum Reply {
  Ignore,
  Sidebar,
  Overlay { token: String },
}

pub(crate) struct RexNative {
  state: Arc<Mutex<State>>,
  socket_path: PathBuf,
}

impl RexNative {
  /// Connect to the Rex server and start the helper listener. Returns
  /// `None` outside a Rex pane or when the server cannot be found.
  pub(crate) fn start(ui_tx: UnboundedSender<UiInput>) -> Option<RexNative> {
    let main_block = std::env::var("REX_BLOCK").ok()?;
    let session_id = std::env::var("REX_SESSION")
      .ok()
      .filter(|value| !value.is_empty())
      .or_else(|| rex_json_value("whoami", "--json", "session_id"))?;
    let endpoint = std::env::var("REX_SERVER")
      .ok()
      .filter(|value| !value.is_empty())
      .or_else(|| rex_json_value("server", "status --autostart=false --json", "endpoint"))?;
    let endpoint = endpoint
      .strip_prefix("unix://")
      .unwrap_or(&endpoint)
      .to_string();
    let endpoint = percent_decode(&endpoint);
    let exe = std::env::current_exe()
      .ok()
      .and_then(|path| path.to_str().map(str::to_string))
      .unwrap_or_else(|| "eukhe".to_string());
    let socket_path = std::env::temp_dir().join(format!("eukhe-rex-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).ok()?;
    listener.set_nonblocking(true).ok()?;
    let sock = socket_path.to_string_lossy().into_owned();
    let stopped = Arc::new(AtomicBool::new(false));
    let (requests_tx, requests_rx) = std::sync::mpsc::channel::<ControlRequest>();
    let state = Arc::new(Mutex::new(State {
      session_id: session_id.clone(),
      main_block,
      exe,
      sock,
      ui_tx,
      requests: requests_tx,
      sidebar: Sidebar {
        size: None,
        writer: None,
        block_id: None,
        last_frame: None,
        closed: false,
      },
      sidebar_requested: false,
      overlay: None,
      overlay_generation: 0,
      overlay_failed: false,
      stopped: Arc::clone(&stopped),
    }));
    let socket = control_socket(&endpoint)?;
    {
      let state = Arc::clone(&state);
      std::thread::spawn(move || host_connections(&listener, &state));
    }
    {
      let state = Arc::clone(&state);
      std::thread::spawn(move || control_loop(socket, &state, &requests_rx));
    }
    state.lock().ok()?.request(
      "session.attach",
      json!({"session_id": session_id}),
      Reply::Ignore,
    );
    Some(RexNative { state, socket_path })
  }

  /// Render the sidebar and the open panel into their Rex panes.
  pub(crate) fn paint(&self, view: &mut AgentView) {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let (sidebar_cols, sidebar_rows, sidebar_writer) = {
      let Ok(mut state) = self.state.lock() else {
        return;
      };
      if !state.sidebar_requested && !state.sidebar.closed {
        state.request_sidebar_split(rows);
      }
      (
        state.sidebar.size.map(|size| size.0 as usize),
        state.sidebar.size.map(|size| size.1 as usize),
        state.sidebar.writer.clone(),
      )
    };
    if let (Some(width), Some(height), Some(writer)) = (sidebar_cols, sidebar_rows, sidebar_writer)
    {
      let rows = sidebar::render(view, width, height);
      let frame = frame::ansi_frame(&rows, width, height);
      let Ok(mut state) = self.state.lock() else {
        return;
      };
      if state.sidebar.last_frame.as_deref() != Some(frame.as_str()) {
        let _ = writer.send(json!({"type": "frame", "data": base64_frame(&frame)}).to_string());
        state.sidebar.last_frame = Some(frame);
      }
    }

    let (existing_size, sidebar_cols) = {
      let Ok(state) = self.state.lock() else {
        return;
      };
      (
        state
          .overlay
          .as_ref()
          .map(|overlay| overlay.size.unwrap_or(overlay.requested_size)),
        state.sidebar.size.map_or(0, |size| size.0 as usize),
      )
    };
    let window_cols = (cols as usize + sidebar_cols).max(20);
    let window_rows = (rows as usize).max(8);
    let ((planned_cols, planned_rows), bounds) = overlay_geometry(window_cols, window_rows);
    let (render_cols, render_rows) = existing_size.map_or((planned_cols, planned_rows), |size| {
      (size.0 as usize, size.1 as usize)
    });
    let content = view.render_rex_overlay(render_cols, render_rows);
    let Ok(mut state) = self.state.lock() else {
      return;
    };
    if let Some(lines) = content {
      if state.overlay.is_none() {
        if state.overlay_failed {
          return;
        }
        state.create_overlay((planned_cols as u16, planned_rows as u16), bounds);
      } else if let Some(overlay) = state.overlay.as_mut() {
        let (width, height) = overlay.size.unwrap_or(overlay.requested_size);
        let frame = frame::ansi_frame(&lines, width as usize, height as usize);
        if overlay.last_frame.as_deref() != Some(frame.as_str()) {
          if let Some(writer) = &overlay.writer {
            let _ = writer.send(json!({"type": "frame", "data": base64_frame(&frame)}).to_string());
            overlay.last_frame = Some(frame);
          }
        }
      }
    } else {
      if state.overlay.is_some() {
        state.close_overlay();
      }
      state.overlay_failed = false;
    }
  }

  /// Close the panes this UI created and stop its threads.
  pub(crate) fn shutdown(&self) {
    let Ok(mut state) = self.state.lock() else {
      return;
    };
    state.stopped.store(true, Ordering::Release);
    if let Some(overlay) = state.overlay.take() {
      if let Some(layer_id) = overlay.layer_id {
        state.request(
          "session.close_layer",
          json!({"session_id": state.session_id, "layer_id": layer_id}),
          Reply::Ignore,
        );
      }
    }
    if let Some(block_id) = state.sidebar.block_id.clone() {
      state.request(
        "block.close",
        json!({"session_id": state.session_id, "block_id": block_id}),
        Reply::Ignore,
      );
    }
    drop(state);
    std::thread::sleep(Duration::from_millis(80));
    let _ = std::fs::remove_file(&self.socket_path);
  }
}

fn base64_frame(frame: &str) -> String {
  base64::engine::general_purpose::STANDARD.encode(frame.as_bytes())
}

fn terminal_layout(exe: &str, sock: &str, token: &str, label: &str, cols: u16, rows: u16) -> Value {
  json!({
    "block": {
      "flavor": "com.superlogical.terminal.shell",
      "label": label,
      "options": {
        "shell": "none",
        "login": false,
        "command": [exe, PANE_ARG, sock, token],
        "size": {"columns": cols.max(1), "rows": rows.max(1)},
      },
    },
  })
}

fn overlay_geometry(window_cols: usize, window_rows: usize) -> ((usize, usize), [f64; 4]) {
  let cols = ((window_cols * 4) / 5).max(1).min(window_cols);
  let rows = ((window_rows * 3) / 5).max(1).min(window_rows);
  let x = (window_cols.saturating_sub(cols)) as f64 / (2.0 * window_cols as f64);
  let y = (window_rows.saturating_sub(rows)) as f64 / (2.0 * window_rows as f64);
  let width = cols as f64 / window_cols as f64;
  let height = rows as f64 / window_rows as f64;
  ((cols, rows), [x, y, width, height])
}

fn rex_json_value(field: &str, args: &str, json_field: &str) -> Option<String> {
  let rex =
    std::env::var("REX_BIN_DIR").map_or_else(|_| "rex".to_string(), |dir| format!("{dir}/rex"));
  let output = std::process::Command::new(rex)
    .arg(field)
    .args(args.split_whitespace())
    .output()
    .ok()?;
  if !output.status.success() {
    return None;
  }
  let value: Value = serde_json::from_slice(&output.stdout).ok()?;
  value
    .get(json_field)
    .and_then(Value::as_str)
    .filter(|value| !value.is_empty())
    .map(str::to_string)
}

fn percent_decode(value: &str) -> String {
  let bytes = value.as_bytes();
  let mut out = Vec::with_capacity(bytes.len());
  let mut index = 0;
  while index < bytes.len() {
    if bytes[index] == b'%' && index + 2 < bytes.len() {
      if let (Some(high), Some(low)) = (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
        out.push(high << 4 | low);
        index += 3;
        continue;
      }
    }
    out.push(bytes[index]);
    index += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
  match byte {
    b'0'..=b'9' => Some(byte - b'0'),
    b'a'..=b'f' => Some(byte - b'a' + 10),
    b'A'..=b'F' => Some(byte - b'A' + 10),
    _ => None,
  }
}

fn control_socket(endpoint: &str) -> Option<ws::WebSocket> {
  let stream = UnixStream::connect(endpoint).ok()?;
  let mut socket = ws::WebSocket::connect(stream).ok()?;
  let hello = json!({
    "type": "hello",
    "api_revision": 7,
    "client": {"kind": "app", "name": "eukhe"},
  });
  socket.send_text(&hello.to_string()).ok()?;
  let deadline = Instant::now() + Duration::from_secs(2);
  while Instant::now() < deadline {
    match socket.read() {
      Ok(Some(ws::Message::Text(text))) => {
        if serde_json::from_str::<Value>(&text)
          .ok()
          .and_then(|value| {
            value
              .get("type")
              .and_then(Value::as_str)
              .map(str::to_string)
          })
          .as_deref()
          == Some("welcome")
        {
          return Some(socket);
        }
      }
      Ok(Some(ws::Message::Close)) | Err(_) => return None,
      _ => {}
    }
  }
  None
}

fn control_loop(
  mut socket: ws::WebSocket,
  state: &Arc<Mutex<State>>,
  requests: &std::sync::mpsc::Receiver<ControlRequest>,
) {
  let stopped = state.lock().map_or_else(
    |_| Arc::new(AtomicBool::new(true)),
    |state| Arc::clone(&state.stopped),
  );
  let mut pending: HashMap<u64, Reply> = HashMap::new();
  let mut next_id = 1u64;
  while !stopped.load(Ordering::Acquire) {
    while let Ok(request) = requests.try_recv() {
      let id = next_id;
      next_id += 1;
      let message = json!({
        "type": "request",
        "id": id.to_string(),
        "method": request.method,
        "payload": request.payload,
      });
      if socket.send_text(&message.to_string()).is_err() {
        return;
      }
      pending.insert(id, request.reply);
    }
    match socket.read() {
      Ok(Some(ws::Message::Text(text))) => handle_server_text(&text, &mut pending, state),
      Ok(Some(ws::Message::Close)) | Err(_) => return,
      _ => {}
    }
  }
  let _ = socket.send_close();
}

fn handle_server_text(text: &str, pending: &mut HashMap<u64, Reply>, state: &Arc<Mutex<State>>) {
  let Ok(value) = serde_json::from_str::<Value>(text) else {
    return;
  };
  if value.get("type").and_then(Value::as_str) != Some("response") {
    return;
  }
  let Some(id) = value
    .get("id")
    .and_then(Value::as_str)
    .and_then(|id| id.parse::<u64>().ok())
  else {
    return;
  };
  let Some(reply) = pending.remove(&id) else {
    return;
  };
  let failed = value.get("error").is_some_and(|error| !error.is_null());
  let payload = value.get("payload").cloned().unwrap_or(Value::Null);
  let Ok(mut state) = state.lock() else {
    return;
  };
  match reply {
    Reply::Ignore => {}
    Reply::Sidebar => {
      if failed {
        state.sidebar.closed = true;
      } else if let Some(block_id) = first_block_id(&payload) {
        state.sidebar.block_id = Some(block_id);
        state.focus_main();
      }
      state.poke();
    }
    Reply::Overlay { token } => {
      if failed {
        if state
          .overlay
          .as_ref()
          .is_some_and(|overlay| overlay.token == token)
        {
          state.overlay = None;
          state.overlay_failed = true;
        }
      } else if let Some(overlay) = state
        .overlay
        .as_mut()
        .filter(|overlay| overlay.token == token)
      {
        overlay.layer_id = payload
          .get("layer_id")
          .and_then(Value::as_str)
          .map(str::to_string);
      } else if let Some(layer_id) = payload.get("layer_id").and_then(Value::as_str) {
        let session_id = state.session_id.clone();
        state.request(
          "session.close_layer",
          json!({"session_id": session_id, "layer_id": layer_id}),
          Reply::Ignore,
        );
      }
      state.poke();
    }
  }
}

fn first_block_id(payload: &Value) -> Option<String> {
  payload
    .get("block_ids")
    .and_then(Value::as_array)
    .and_then(|blocks| blocks.first())
    .and_then(Value::as_str)
    .map(str::to_string)
}

fn host_connections(listener: &UnixListener, state: &Arc<Mutex<State>>) {
  let stopped = state.lock().map_or_else(
    |_| Arc::new(AtomicBool::new(true)),
    |state| Arc::clone(&state.stopped),
  );
  while !stopped.load(Ordering::Acquire) {
    match listener.accept() {
      Ok((stream, _)) => {
        let state = Arc::clone(state);
        std::thread::spawn(move || handle_connection(stream, &state));
      }
      Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
        std::thread::sleep(Duration::from_millis(20));
      }
      Err(_) => return,
    }
  }
}

fn handle_connection(stream: UnixStream, state: &Arc<Mutex<State>>) {
  let Ok(writer_stream) = stream.try_clone() else {
    return;
  };
  let (frame_tx, frame_rx) = std::sync::mpsc::channel::<String>();
  std::thread::spawn(move || {
    let mut writer = writer_stream;
    while let Ok(line) = frame_rx.recv() {
      if writer.write_all(line.as_bytes()).is_err() || writer.write_all(b"\n").is_err() {
        break;
      }
      let _ = writer.flush();
    }
  });
  let mut reader = BufReader::new(stream);
  let mut line = String::new();
  let mut surface: Option<(bool, String)> = None;
  loop {
    line.clear();
    match reader.read_line(&mut line) {
      Ok(0) | Err(_) => break,
      Ok(_) => {}
    }
    let Ok(message) = serde_json::from_str::<Value>(&line) else {
      continue;
    };
    match message.get("type").and_then(Value::as_str) {
      Some("hello") => {
        let token = message
          .get("id")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_string();
        let cols = message.get("cols").and_then(Value::as_u64).unwrap_or(80) as u16;
        let rows = message.get("rows").and_then(Value::as_u64).unwrap_or(24) as u16;
        let Ok(mut state) = state.lock() else {
          break;
        };
        if token == SIDEBAR_TOKEN {
          state.sidebar.size = Some((cols, rows));
          state.sidebar.writer = Some(frame_tx.clone());
          state.sidebar.last_frame = None;
          surface = Some((true, token));
        } else if let Some(overlay) = state
          .overlay
          .as_mut()
          .filter(|overlay| overlay.token == token)
        {
          overlay.size = Some((cols, rows));
          overlay.writer = Some(frame_tx.clone());
          overlay.last_frame = None;
          surface = Some((false, token));
        }
        state.poke();
      }
      Some("resize") => {
        let cols = message.get("cols").and_then(Value::as_u64).unwrap_or(80) as u16;
        let rows = message.get("rows").and_then(Value::as_u64).unwrap_or(24) as u16;
        if let Some((sidebar, token)) = &surface {
          if let Ok(mut state) = state.lock() {
            if *sidebar {
              state.sidebar.size = Some((cols, rows));
              state.sidebar.last_frame = None;
            } else if let Some(overlay) = state
              .overlay
              .as_mut()
              .filter(|overlay| &overlay.token == token)
            {
              overlay.size = Some((cols, rows));
              overlay.last_frame = None;
            }
            state.poke();
          }
        }
      }
      Some("input" | "paste") => {
        if let Some(input) = helper::decode_input(&message) {
          if let Ok(state) = state.lock() {
            let _ = state.ui_tx.send(input);
          }
        }
      }
      _ => {}
    }
  }
  if let Some((sidebar, token)) = surface {
    if let Ok(mut state) = state.lock() {
      if sidebar {
        state.sidebar.writer = None;
        state.sidebar.size = None;
        state.sidebar.closed = true;
      } else if state
        .overlay
        .as_ref()
        .is_some_and(|overlay| overlay.token == token)
      {
        state.overlay = None;
        if !state.stopped.load(Ordering::Acquire) {
          let _ = state.ui_tx.send(UiInput::Key(KeyEvent::new(
            KeyCode::Esc,
            KeyModifiers::NONE,
          )));
          state.focus_main();
        }
      }
      state.poke();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn overlay_geometry_stays_inside_the_window() {
    for (cols, rows) in [(20usize, 8usize), (120, 40), (500, 200)] {
      let ((width, height), bounds) = overlay_geometry(cols, rows);
      assert!(width >= 1 && width <= cols);
      assert!(height >= 1 && height <= rows);
      assert!(bounds[0] >= 0.0 && bounds[1] >= 0.0);
      assert!(bounds[2] > 0.0 && bounds[3] > 0.0);
      assert!(bounds[0] + bounds[2] <= 1.0 + 1e-9);
      assert!(bounds[1] + bounds[3] <= 1.0 + 1e-9);
    }
  }

  #[test]
  fn percent_decodes_rex_socket_paths() {
    assert_eq!(
      percent_decode("/tmp/Application%20Support/rex.sock"),
      "/tmp/Application Support/rex.sock"
    );
    assert_eq!(percent_decode("plain/path"), "plain/path");
    assert_eq!(percent_decode("bad/%zz"), "bad/%zz");
  }
}
