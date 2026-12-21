use super::*;
use eukhe_tui::agents_view::{run_agents_view, AgentsViewOptions, AgentsViewUiMode};
use std::ffi::OsString;

struct IsolatedAgentDir(Option<OsString>);

impl Drop for IsolatedAgentDir {
  fn drop(&mut self) {
    let variable = "EUKHE_CODING_AGENT_DIR";
    if let Some(previous) = &self.0 {
      std::env::set_var(variable, previous);
    } else {
      std::env::remove_var(variable);
    }
  }
}

/// Run only on a disposable PTY with output capture disabled. The real
/// terminal renderer prints each surface after its `PTY_SURFACE` marker.
/// All daemon/session/log paths are temporary. Type @worker-1 refresh,
/// wait for worker-latest/nav-latest, exercise Alt+A Right Right Right Up,
/// then Left Left. In the agents view, Down Up then Escape returns to the
/// chat; verify the fresh worker/tool there, then Ctrl+D finishes.
#[test]
#[ignore = "requires an isolated PTY and interactive navigation"]
fn navigation_pty_smoke() {
  let dir = tempfile::TempDir::new().expect("isolated session directory");
  let variable = "EUKHE_CODING_AGENT_DIR";
  let _agent_dir = IsolatedAgentDir(std::env::var_os(variable));
  std::env::set_var(variable, dir.path().join("agent-state"));
  let socket = dir.path().join("navigation.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let mut roster = roster((1..=256).map(helper));
  for row in roster.as_array_mut().expect("initial roster rows") {
    row["summary"]["lifecycle"] = json!("live");
  }
  let server = std::thread::spawn(move || {
    let mut refreshed = false;
    for stage in 0..3 {
      serve_navigation(&listener, &mut roster, &mut refreshed, stage);
    }
    refreshed
  });
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let mut session_options = options(socket.clone());
  session_options.cwd = dir.path().to_path_buf();
  session_options.session_dir = Some(dir.path().join("sessions"));
  eprintln!("PTY_SURFACE=chat-initial; capture the actual terminal frame below.");
  eprintln!("Type @worker-1 refresh, wait for worker-latest/nav-latest. Exercise Alt+A Right Right Right Up, then Left Left.");
  let outcome = runtime
    .block_on(run_interactive(session_options.clone(), UiMode::Terminal))
    .expect("terminal chat run");
  assert!(
    outcome.return_to_agents_view,
    "the first Left hands off to the agents view"
  );
  assert!(
    outcome.agents_view_scope.is_none(),
    "the original empty-prompt Left route opens the global agents panel"
  );
  eprintln!("PTY_SURFACE=agents; capture worker-latest, exercise Left Down Up, then Escape.");
  let run = runtime
    .block_on(run_agents_view(
      AgentsViewOptions {
        socket_path: socket,
        cwd: dir.path().to_path_buf(),
        session_dir: Some(dir.path().join("sessions")),
        theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
        version: "0.0.0".to_string(),
        anchor_session_id: Some(outcome.session_id),
        return_active_session_id: Some(outcome.active_session_id),
        scope: outcome.agents_view_scope,
        query: None,
        expanded_ancestors: Vec::new(),
        selected_row_identity: None,
        selected_key: None,
        status_message: None,
        keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
        show_hardware_cursor: false,
        screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
        incident_notice_state: None,
        create_config: json!({}),
      },
      AgentsViewUiMode::Terminal,
      None,
    ))
    .expect("terminal agents run");
  assert!(
    !run.outcome.scope_popped,
    "the original global panel route does not pop a scope"
  );
  assert_eq!(
    run.outcome.selection,
    Some(SessionSelection::Attach("s1".to_string()))
  );
  if let Some(link) = run.link {
    link.close();
  }
  session_options.session = run.outcome.selection.expect("return chat selected");
  session_options.restore_dock_focus = run.outcome.scope_back;
  eprintln!("PTY_SURFACE=chat-return; capture worker-latest/nav-latest, then Ctrl+D.");
  let returned = runtime
    .block_on(run_interactive(session_options, UiMode::Terminal))
    .expect("returned terminal chat run");
  assert!(
    !returned.return_to_agents_view,
    "Ctrl+D ends only the isolated fixture"
  );
  assert!(
    server.join().expect("mock supervisor exits"),
    "the live roster update was delivered"
  );
  eprintln!("PTY_SURFACE=complete; actual chat/agents/chat frames precede this marker.");
}

fn serve_navigation(
  listener: &UnixListener,
  roster: &mut Value,
  refreshed: &mut bool,
  stage: usize,
) {
  let (stream, _) = listener.accept().expect("accept isolated terminal client");
  let mut writer = stream.try_clone().expect("clone isolated mock socket");
  supervisor_wire::write_json(&mut writer, &supervisor_wire::hello(json!([])));
  for request in commands::read(stream) {
    let (id, kind, command) = request.parts();
    let data = match kind {
      "attach" => {
        let mut data = attach_data();
        data["snapshot"]["state"]["sessionName"] = json!(if stage == 0 {
          "PTY initial chat"
        } else {
          "PTY returned chat"
        });
        data
      }
      "roster_subscribe" => json!({"roster": roster}),
      _ => json!({}),
    };
    supervisor_wire::write_json(
      &mut writer,
      &json!({
        "type": "response", "id": id, "command": kind, "success": true, "data": data,
      }),
    );
    if kind == "prompt" && command["activeSessionId"] == "c1-live" {
      let mut latest = worker(true);
      latest["summary"]["lifecycle"] = json!("live");
      latest["summary"]["sessionName"] = json!("000-worker-latest");
      latest["summary"]["currentTool"]["name"] = json!("nav-latest");
      let first_worker = roster
        .as_array_mut()
        .expect("roster rows")
        .iter_mut()
        .find(|row| row["agentId"] == "c1")
        .expect("the fixture's first worker");
      *first_worker = latest.clone();
      supervisor_wire::write_json(
        &mut writer,
        &json!({
          "type": "roster_update", "changed": [latest], "removed": [],
        }),
      );
      *refreshed = true;
    }
  }
}
