use std::path::Path;
use std::sync::{Arc, Mutex};

use eukhe_types::platform::transport::bind_tokio;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::{lock, Memory, NoModel};

/// A memory owner at the real socket boundary. Its first keyed append remains
/// admitted but unanswered until released; cancellation frames are a test failure.
pub(super) struct MemoryPeer {
  pub(super) memory: Memory,
  entered: oneshot::Receiver<()>,
  release: Option<oneshot::Sender<()>>,
  requests: Arc<Mutex<Vec<Value>>>,
  task: JoinHandle<()>,
}

impl MemoryPeer {
  pub(super) async fn open(dir: &Path) -> Self {
    std::fs::create_dir_all(dir).unwrap();
    let listener = bind_tokio(&dir.join("lock")).unwrap();
    let (started, entered) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let task = tokio::spawn(async move {
      let (stream, _) = listener.accept().await.unwrap();
      let (reader, mut writer) = stream.into_split();
      let mut reader = BufReader::new(reader);
      let mut line = String::new();
      let mut started = Some(started);
      let mut released = Some(released);
      let mut appended = 0;
      loop {
        line.clear();
        if reader.read_line(&mut line).await.unwrap() == 0 {
          return;
        }
        let frame: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
          frame["frame"], "request",
          "an admitted append must not be cancelled"
        );
        let request = &frame["request"];
        lock(&recorded).push(request.clone());
        let reply = match request["op"].as_str().unwrap() {
          "append" => {
            assert!(
              request["key"].is_object(),
              "the logger must use keyed appends"
            );
            if let Some(started) = started.take() {
              started.send(()).unwrap();
              released.take().unwrap().await.unwrap();
            }
            let id = appended;
            appended += 1;
            json!({ "reply": "appended", "id": id })
          }
          "persist" => json!({ "reply": "persisting" }),
          operation => panic!("unexpected memory request: {operation}"),
        };
        let response = json!({ "id": frame["id"], "outcome": { "ok": reply } });
        let mut bytes = serde_json::to_vec(&response).unwrap();
        bytes.push(b'\n');
        writer.write_all(&bytes).await.unwrap();
      }
    });
    let memory = Memory::open(dir, Arc::new(NoModel)).await.unwrap();
    Self {
      memory,
      entered,
      release: Some(release),
      requests,
      task,
    }
  }

  pub(super) async fn wait_for_append(&mut self) {
    (&mut self.entered).await.unwrap();
  }

  pub(super) fn release(&mut self) {
    self.release.take().unwrap().send(()).unwrap();
  }

  pub(super) fn requests(&self) -> Vec<Value> {
    lock(&self.requests).clone()
  }
}

impl Drop for MemoryPeer {
  fn drop(&mut self) {
    self.task.abort();
  }
}
