#![cfg(unix)]
#![allow(clippy::large_futures)]

mod commands;
mod headless;
mod supervisor_wire;
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

enum Refresh {
  Immediate(Result<Value, &'static str>),
  Stalled,
  BeforeAttachCatalog,
}

fn serve(listener: &UnixListener, refresh: &Refresh) -> Vec<Value> {
  let (stream, _) = listener.accept().expect("accept");
  let mut writer = stream.try_clone().expect("clone mock socket");
  write_json(&mut writer, &supervisor_wire::hello(json!([])));
  let mut received = Vec::new();
  let mut catalogs = 0;
  let mut deferred = None;
  for request in commands::read(stream) {
    let (id, command_type, command) = request.parts();
    let answer: Result<Value, &str> = match command_type {
      "attach" => Ok(attach_data()),
      "get_model_catalog" => {
        catalogs += 1;
        match refresh {
          Refresh::Immediate(_) => Err("catalog unavailable"),
          Refresh::Stalled => continue,
          Refresh::BeforeAttachCatalog => {
            deferred = Some(json!({
              "type": "response", "id": id, "command": command_type, "success": true,
              "data": { "models": [], "lines": ["obsolete catalog"] },
            }));
            continue;
          }
        }
      }
      "refresh_models" => {
        received.push(command.clone());
        match refresh {
          Refresh::Immediate(answer) => answer.clone(),
          Refresh::Stalled => continue,
          Refresh::BeforeAttachCatalog => Ok(refreshed_answer()),
        }
      }
      "get_connection_state" if !received.is_empty() => {
        if let Some(response) = deferred.take() {
          write_json(&mut writer, &response);
        }
        Ok(json!({}))
      }
      _ => Ok(json!({})),
    };
    let mut response = json!({
        "type": "response",
        "id": id,
        "command": command_type,
        "success": answer.is_ok(),
    });
    match answer {
      Ok(data) => response["data"] = data,
      Err(error) => response["error"] = json!(error),
    }
    write_json(&mut writer, &response);
  }
  assert_eq!(catalogs, 1);
  assert!(deferred.is_none());
  received
}

fn attach_data() -> Value {
  json!({
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "activeSessionId": "s1",
      "snapshot": {
          "activeSessionId": "s1",
          "summary": { "id": "s1", "cwd": "/tmp" },
          "state": {
              "activeSessionId": "s1",
              "cwd": "/tmp",
              "sessionId": "sess-1",
              "model": "faux-1",
              "isStreaming": false,
              "isCompacting": false,
              "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
          },
          "messages": [],
          "lastEventSequence": 0,
          "lastEventCursor": null,
      },
      "client": { "id": "mock", "capabilities": [] },
      "lastEventSequence": 0,
      "lastEventCursor": null,
  })
}

fn refreshed_answer() -> Value {
  json!({
      "models": [{
          "id": "refreshed-1",
          "name": "Refreshed One",
          "api": "openai-responses",
          "provider": "prov",
          "baseUrl": "https://prov.test/v1",
          "reasoning": false,
          "input": ["text"],
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
          "contextWindow": 128_000,
          "maxTokens": 8_192,
          "thinkingLevels": [],
          "serviceTiers": [],
      }],
      "configuredProviders": ["prov"],
      "modelsJsonErrors": [],
      "report": {
          "refreshedAt": "2026-11-14T10:00:00.000Z",
          "providers": [{
              "provider": "prov",
              "status": "refreshed",
              "added": [{ "id": "refreshed-1", "name": "Refreshed One" }],
              "known": 2,
          }],
      },
      "lines": [
          "Model lists refreshed at 11:00",
          "prov: 1 new, 2 already known",
          "  prov/refreshed-1  Refreshed One",
      ],
  })
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    session: SessionSelection::Attach("s1".to_string()),
    ..headless::options(socket)
  }
}

fn run(refresh: Refresh, steps: Vec<HeadlessStep>) -> (Vec<String>, Vec<Value>) {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let handle = std::thread::spawn(move || serve(&listener, &refresh));
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: 120,
    height: 30,
  };
  let frames = runtime
    .block_on(async {
      tokio::time::timeout(
        Duration::from_secs(1),
        run_interactive(options(socket), UiMode::Headless(plan)),
      )
      .await
      .expect("refresh and menu frames must not wait on stalled requests")
    })
    .expect("interactive run")
    .frames;
  drop(runtime);
  let received = handle.join().expect("mock supervisor finished");
  (frames, received)
}

fn submit(text: &str) -> HeadlessStep {
  HeadlessStep::Submit(text.to_string())
}

fn wait(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  }
}

#[test]
fn the_refresh_shows_its_report() {
  let (frames, received) = run(
    Refresh::Immediate(Ok(refreshed_answer())),
    vec![
      wait("[M] faux-1"),
      submit("/model refresh"),
      wait("Refreshing model lists..."),
      wait("prov: 1 new, 2 already known"),
      wait("prov/refreshed-1  Refreshed One"),
      HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    ],
  );
  let all = frames.join("\n---frame---\n");
  assert!(
    frames.iter().any(|frame| {
      frame.contains("Model lists refreshed at 11:00")
        && frame.contains("prov: 1 new, 2 already known")
        && frame.contains("prov/refreshed-1  Refreshed One")
    }),
    "frames:\n{all}"
  );
  assert_eq!(
    received,
    vec![json!({ "type": "refresh_models", "activeSessionId": "s1" })],
    "frames:\n{all}"
  );
}

#[test]
fn a_refused_refresh_is_the_error_row() {
  let (frames, received) = run(
    Refresh::Immediate(Err("the overlay does not write")),
    vec![
      wait("[M] faux-1"),
      wait("Could not load model catalog:"),
      wait("catalog unavailable"),
      submit("/model refresh"),
      wait("the overlay does not write"),
      HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    ],
  );
  let all = frames.join("\n---frame---\n");
  assert_eq!(received.len(), 1, "frames:\n{all}");
  assert!(all.contains("catalog unavailable"), "frames:\n{all}");
  assert!(all.contains("the overlay does not write"), "frames:\n{all}");
}

#[test]
fn a_stalled_refresh_allows_search_cancel_and_reopen_without_another_load() {
  let (frames, received) = run(
    Refresh::Stalled,
    vec![
      HeadlessStep::FrameGate,
      wait("[M] faux-1"),
      submit("/model refresh"),
      wait("Refreshing model lists..."),
      submit("/model"),
      wait("Loading models..."),
      HeadlessStep::Type("zebra".into()),
      wait("zebra"),
      HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
      HeadlessStep::WaitGone {
        needle: "Loading models...".into(),
        timeout_ms: 900,
      },
      submit("/model"),
      wait("Loading models..."),
    ],
  );
  assert_eq!(received.len(), 1);
  let mut loading = frames
    .iter()
    .filter(|frame| frame.contains("Loading models..."));
  assert!(loading.any(|frame| frame.contains("Search models")));
  assert!(loading.any(|frame| frame.contains("zebra")));
  assert!(loading.any(|frame| frame.contains("Search models") && !frame.contains("zebra")));
}

#[test]
fn a_late_attach_catalog_cannot_replace_the_refresh_in_the_picker() {
  let (frames, received) = run(
    Refresh::BeforeAttachCatalog,
    vec![
      HeadlessStep::FrameGate,
      wait("[M] faux-1"),
      submit("/model refresh"),
      wait("prov/refreshed-1  Refreshed One"),
      submit("/model"),
      wait("Search models"),
      HeadlessStep::Type("FRESH".into()),
      wait("FRESH"),
    ],
  );
  assert_eq!(received.len(), 1);
  assert!(!frames
    .iter()
    .any(|frame| frame.contains("obsolete catalog")));
  let picker = frames.last().expect("picker frame");
  assert!(picker.contains("FRESH"), "{picker}");
  assert!(
    picker
      .lines()
      .any(|line| line.starts_with('>') && line.contains("Refreshed One")),
    "{picker}"
  );
}
