#![allow(dead_code)] // each including test binary uses its own subset

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const WAIT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
  Sent { recipient: String, text: String },
  Typing { stop: bool },
  Receipt { timestamp: u64 },
  Other { method: String },
}

#[derive(Default)]
struct State {
  seen: Vec<Seen>,
  to_gateway: Option<File>,
}

struct Shared {
  state: Mutex<State>,
  changed: Condvar,
}

impl Shared {
  fn lock(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn wait_for<T>(&self, what: &str, mut ready: impl FnMut(&State) -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    let mut state = self.lock();
    loop {
      if let Some(value) = ready(&state) {
        return value;
      }
      let left = deadline.saturating_duration_since(Instant::now());
      assert!(
        !left.is_zero(),
        "{what}: not within {WAIT:?}; the gateway did {:#?}",
        state.seen
      );
      state = self
        .changed
        .wait_timeout(state, left)
        .unwrap_or_else(PoisonError::into_inner)
        .0;
    }
  }
}

#[derive(Debug, Clone, Copy)]
pub struct Said {
  from: usize,
  timestamp: u64,
}

pub struct FakeSignalCli {
  pub cli_path: PathBuf,
  account: String,
  sender: String,
  shared: Arc<Shared>,
  next_timestamp: Mutex<u64>,
}

impl Drop for FakeSignalCli {
  fn drop(&mut self) {
    self.shared.lock().to_gateway = None;
  }
}

impl FakeSignalCli {
  pub fn start(dir: &Path, account: &str, sender: &str) -> FakeSignalCli {
    let from_gateway = dir.join("signal-cli.in");
    let to_gateway = dir.join("signal-cli.out");
    for fifo in [&from_gateway, &to_gateway] {
      nix::unistd::mkfifo(fifo.as_path(), nix::sys::stat::Mode::S_IRWXU).expect("make a FIFO");
    }
    let cli_path = dir.join("signal-cli");
    std::fs::write(
            &cli_path,
            format!(
                "#!/bin/sh\n\
                 if [ \"$#\" -ne 3 ] || [ \"$1\" != -a ] || [ \"$2\" != '{account}' ] || [ \"$3\" != jsonRpc ]; then\n\
                 \techo \"fake signal-cli: unexpected arguments: $*\" >&2\n\
                 \texit 2\n\
                 fi\n\
                 while IFS= read -r line; do printf '%s\\n' \"$line\"; done <'{to}' &\n\
                 exec >'{from}'\n\
                 while IFS= read -r line; do printf '%s\\n' \"$line\"; done\n",
                to = to_gateway.display(),
                from = from_gateway.display(),
            ),
        )
        .expect("write the fake signal-cli");
    std::fs::set_permissions(&cli_path, std::fs::Permissions::from_mode(0o755))
      .expect("make the fake signal-cli executable");
    let shared = Arc::new(Shared {
      state: Mutex::default(),
      changed: Condvar::new(),
    });
    let served = Arc::clone(&shared);
    let linked_account = account.to_owned();
    std::thread::spawn(move || loop {
      let Ok(requests) = File::open(&from_gateway) else {
        return;
      };
      let Ok(answers) = std::fs::OpenOptions::new().write(true).open(&to_gateway) else {
        return;
      };
      served.lock().to_gateway = Some(answers);
      served.changed.notify_all();
      serve(BufReader::new(requests), &served, &linked_account);
      served.lock().to_gateway = None;
      served.changed.notify_all();
    });
    FakeSignalCli {
      cli_path,
      account: account.to_owned(),
      sender: sender.to_owned(),
      shared,
      next_timestamp: Mutex::new(1_700_000_000_000),
    }
  }

  pub fn wait_started(&self) {
    self
      .shared
      .wait_for("the gateway starts signal-cli", |state| {
        state.to_gateway.as_ref().map(|_| ())
      });
  }

  pub fn wait_stopped(&self) {
    self
      .shared
      .wait_for("the gateway stops signal-cli", |state| {
        state.to_gateway.is_none().then_some(())
      });
  }

  pub fn seen(&self) -> Vec<Seen> {
    self.shared.lock().seen.clone()
  }

  pub fn say(&self, text: &str) -> Said {
    self.say_from(&self.sender, text)
  }

  pub fn say_from(&self, sender: &str, text: &str) -> Said {
    let timestamp = {
      let mut next = self
        .next_timestamp
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      *next += 1;
      *next
    };
    let mut envelope = json!({
      "source": sender,
      "sourceNumber": sender,
      "sourceName": "Phone",
      "sourceDevice": 1,
      "timestamp": timestamp,
    });
    let mut data = json!({
      "timestamp": timestamp,
      "message": text,
      "expiresInSeconds": 0,
      "viewOnce": false,
    });
    if sender == self.account {
      data["destinationNumber"] = json!(self.account);
      envelope["syncMessage"] = json!({ "sentMessage": data });
    } else {
      envelope["dataMessage"] = data;
    }
    let notification = json!({
        "jsonrpc": "2.0",
        "method": "receive",
        "params": { "account": self.account, "envelope": envelope },
    });
    let mut state = self.shared.lock();
    let from = state.seen.len();
    let stream = state
      .to_gateway
      .as_mut()
      .expect("signal-cli runs (wait_started first)");
    writeln!(stream, "{notification}").expect("deliver the phone message");
    Said { from, timestamp }
  }

  pub fn exchange(&self, sender: &str, text: &str) -> String {
    let sent = self.say_from(sender, text);
    self.first_reply(&sent, sender)
  }

  pub fn first_reply(&self, said: &Said, expected: &str) -> String {
    self.shared.wait_for("a reply to the sender", |state| {
      state.seen[said.from..].iter().find_map(|seen| {
        let Seen::Sent { recipient, text } = seen else {
          return None;
        };
        assert_eq!(recipient, expected, "wrong recipient for {text}");
        Some(text.clone())
      })
    })
  }

  pub fn wait_reply(&self, said: &Said, needle: &str) -> String {
    self
      .shared
      .wait_for(&format!("a reply containing {needle:?}"), |state| {
        sent_texts(&state.seen[said.from..])
          .find(|text| text.contains(needle))
          .map(str::to_owned)
      })
  }

  pub fn settle_run(&self, said: &Said) -> Vec<String> {
    self.shared.wait_for("the run ends", |state| {
      state.seen[said.from..]
        .contains(&Seen::Typing { stop: true })
        .then_some(())
    });
    let status = self.say("/status");
    let first_blank = self.say(" ");
    let last_blank = self.say(" ");
    let seen = self.shared.wait_for("the barrier's read receipt", |state| {
      receipt_at(&state.seen, last_blank.timestamp).map(|at| state.seen[..at].to_vec())
    });
    let status_from = receipt_at(&seen, status.timestamp).expect("the status read receipt");
    let status_to =
      receipt_at(&seen, first_blank.timestamp).expect("the blank message's read receipt");
    let Some(status_at) = seen[status_from..status_to]
      .iter()
      .rposition(|seen| matches!(seen, Seen::Sent { text, .. } if text.starts_with("Session: ")))
    else {
      panic!("the /status reply: {seen:#?}");
    };
    let status_reply = status_from + status_at;
    seen
      .iter()
      .enumerate()
      .skip(said.from)
      .filter(|(at, _)| *at != status_reply)
      .filter_map(|(_, seen)| match seen {
        Seen::Sent { text, .. } => Some(text.clone()),
        Seen::Typing { .. } | Seen::Receipt { .. } | Seen::Other { .. } => None,
      })
      .collect()
  }

  pub fn assert_run_never_says(&self, said: &Said, needle: &str) -> Vec<String> {
    let replies = self.settle_run(said);
    assert!(
      !replies.iter().any(|text| text.contains(needle)),
      "no message of the run contains {needle:?}: {replies:#?}"
    );
    replies
  }
}

fn sent_texts(seen: &[Seen]) -> impl Iterator<Item = &str> {
  seen.iter().filter_map(|seen| match seen {
    Seen::Sent { text, .. } => Some(text.as_str()),
    Seen::Typing { .. } | Seen::Receipt { .. } | Seen::Other { .. } => None,
  })
}

fn receipt_at(seen: &[Seen], timestamp: u64) -> Option<usize> {
  seen
    .iter()
    .position(|seen| *seen == Seen::Receipt { timestamp })
}

fn serve(requests: BufReader<File>, shared: &Shared, account: &str) {
  let mut timestamp = 1_800_000_000_000u64;
  for line in requests.lines() {
    let Ok(line) = line else { return };
    let request: Value = serde_json::from_str(&line)
      .unwrap_or_else(|error| panic!("the gateway wrote a non-JSON line ({error}): {line}"));
    assert_eq!(request["jsonrpc"], "2.0", "a JSON-RPC 2.0 request: {line}");
    let id = request["id"].clone();
    assert!(id.is_u64(), "a request with a numeric id: {line}");
    let params = &request["params"];
    let (seen, key, outcome) = match request["method"].as_str().unwrap_or_default() {
      "send" => {
        timestamp += 1;
        let recipient = if params["noteToSelf"] == true {
          account
        } else {
          params["recipient"][0].as_str().expect("a recipient")
        };
        (
          Seen::Sent {
            recipient: recipient.to_owned(),
            text: params["message"].as_str().unwrap_or_default().to_owned(),
          },
          "result",
          json!({ "timestamp": timestamp }),
        )
      }
      "sendTyping" => (
        Seen::Typing {
          stop: params["stop"].as_bool().unwrap_or(false),
        },
        "result",
        json!({}),
      ),
      "sendReceipt" => (
        Seen::Receipt {
          timestamp: params["targetTimestamp"][0].as_u64().unwrap_or_default(),
        },
        "result",
        json!({}),
      ),
      method => (
        Seen::Other {
          method: method.to_owned(),
        },
        "error",
        json!({ "code": -32601, "message": "Method not implemented" }),
      ),
    };
    let mut answer = json!({ "jsonrpc": "2.0", "id": id });
    answer[key] = outcome;
    let mut state = shared.lock();
    state.seen.push(seen);
    shared.changed.notify_all();
    let Some(stream) = state.to_gateway.as_mut() else {
      return;
    };
    if writeln!(stream, "{answer}").is_err() {
      return;
    }
  }
}
