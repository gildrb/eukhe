use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_types::daemon::{MemoryLine, MemoryUpdate};
use eukhe_types::pi_ai::{Context, ImageContent, Message, UserContent, UserContentBlock};
use tokio::sync::{mpsc, oneshot};

use super::actor::commit;
use super::{ImportItem, KeyedAppend, Memory, MemoryStatus, RenderedView, Reply, Request, Zoomed};
use crate::session::memory::compactor::tests::{reply, thinking_only, Scripted, Silent};
use crate::session::memory::prompts::{compress_task, merge_task};
use crate::session::memory::saved::VIEW_FILE;
use crate::session::memory::{
  cut, AppendKey, Kind, ResponseStarted, Summarizer, SummarizerFuture, FAILURES, NODE, PLACEHOLDER,
  RETRY, SETTLE_TIMEOUT,
};

type Call = oneshot::Sender<String>;

struct Gated {
  calls: mpsc::UnboundedSender<Call>,
}

impl Summarizer for Gated {
  fn complete(&self, _context: Context, mut started: ResponseStarted) -> SummarizerFuture {
    let (answer, line) = oneshot::channel();
    let asked = self.calls.send(answer);
    Box::pin(async move {
      asked.map_err(|_| anyhow::anyhow!("the test stopped answering"))?;
      let text = line.await?;
      started.signal();
      Ok(reply(&text))
    })
  }
}

type StagedCall = (ResponseStarted, Call);

struct Staged {
  calls: mpsc::UnboundedSender<StagedCall>,
}

impl Summarizer for Staged {
  fn complete(&self, _context: Context, started: ResponseStarted) -> SummarizerFuture {
    let (answer, line) = oneshot::channel();
    let asked = self.calls.send((started, answer));
    Box::pin(async move {
      asked.map_err(|_| anyhow::anyhow!("the test stopped answering"))?;
      let text = line.await?;
      Ok(reply(&text))
    })
  }
}

fn echo(text: String) -> ImportItem {
  ImportItem {
    kind: Kind::Echo,
    text,
    date: "2026-10-12".to_string(),
  }
}

async fn staged_pair(dir: &tempfile::TempDir) -> (Memory, mpsc::UnboundedReceiver<StagedCall>) {
  let (calls, asked) = mpsc::unbounded_channel();
  let memory = Memory::open(dir.path(), Arc::new(Staged { calls }))
    .await
    .unwrap();
  memory
    .import(vec![echo("x".repeat(NODE)), echo("y".repeat(NODE))])
    .await
    .unwrap();
  (memory, asked)
}

#[tokio::test]
async fn a_waiting_compaction_goes_once_the_writers_response_starts() {
  let dir = tempfile::tempdir().unwrap();
  let (memory, mut asked) = staged_pair(&dir).await;
  let _turn = wait_for_the_view(&memory);
  let (mut started, first) = within(asked.recv()).await.unwrap();
  let alone = asked.try_recv().is_err();
  started.signal();
  let (_, second) = within(asked.recv()).await.unwrap();
  let first_open = !first.is_closed();
  first.send("line x".to_string()).unwrap();
  second.send("line y".to_string()).unwrap();
  assert_eq!((alone, first_open), (true, true));
}

#[tokio::test]
async fn a_closing_session_finishes_the_running_calls_and_starts_none() {
  let dir = tempfile::tempdir().unwrap();
  let (memory, mut asked) = staged_pair(&dir).await;
  let turn = wait_for_the_view(&memory);
  let (mut started, first) = within(asked.recv()).await.unwrap();
  turn.abort();
  let closing = memory.clone();
  let close = tokio::spawn(async move { closing.finish_calls(Duration::from_secs(30)).await });
  tokio::time::sleep(Duration::from_millis(100)).await;
  let waited = !close.is_finished();
  started.signal();
  let (_, second) = within(asked.recv()).await.unwrap();
  let line = |c: &str| c.repeat(NODE / 2 + 1);
  first.send(line("x")).unwrap();
  second.send(line("y")).unwrap();
  within(close).await.unwrap().unwrap();
  let status = memory.status().await.unwrap();
  let merge_started = asked.try_recv().is_ok();
  assert_eq!((waited, status.running, merge_started), (true, 0, false));
  memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  memory.append(Kind::Echo, "z").await.unwrap();
  let (_, merge) = within(asked.recv()).await.unwrap();
  merge.send(line("m")).unwrap();
}

fn wait_for_the_view(memory: &Memory) -> tokio::task::JoinHandle<anyhow::Result<RenderedView>> {
  let memory = memory.clone();
  tokio::spawn(async move { memory.settled_history(SETTLE_TIMEOUT, 0).await })
}

async fn settled_text(memory: &Memory) -> String {
  memory
    .settled_history(SETTLE_TIMEOUT, 0)
    .await
    .unwrap()
    .text
}

struct Chat {
  owner: Memory,
  first: Memory,
  second: Memory,
  calls: mpsc::UnboundedReceiver<Call>,
  dir: tempfile::TempDir,
}

async fn open() -> Chat {
  let dir = tempfile::tempdir().unwrap();
  let (calls_sender, calls) = mpsc::unbounded_channel();
  let summarizer: Arc<dyn Summarizer> = Arc::new(Gated {
    calls: calls_sender,
  });
  let owner = Memory::open(dir.path(), Arc::clone(&summarizer))
    .await
    .unwrap();
  let first = Memory::open(dir.path(), Arc::clone(&summarizer))
    .await
    .unwrap();
  let second = Memory::open(dir.path(), summarizer).await.unwrap();
  assert_eq!(
    [owner.owns().await, first.owns().await, second.owns().await],
    [true, false, false]
  );
  Chat {
    owner,
    first,
    second,
    calls,
    dir,
  }
}

async fn within<F: Future>(future: F) -> F::Output {
  tokio::time::timeout(Duration::from_secs(30), future)
    .await
    .expect("the step comes")
}

fn long(id: u64) -> String {
  format!("message {id}: {}", "x".repeat(NODE))
}

#[tokio::test(flavor = "current_thread")]
async fn a_settled_view_never_shows_a_placeholder_while_another_client_appends() {
  let mut chat = open().await;
  chat.second.append(Kind::User, &long(0)).await.unwrap();
  let mut lines = String::new();
  for id in 0..4 {
    let mut view = Box::pin({
      let reader = chat.first.clone();
      async move { reader.settled_history(SETTLE_TIMEOUT, 0).await }
    });
    assert!(
      futures::poll!(view.as_mut()).is_pending(),
      "message {id} is not summarized yet"
    );
    chat.first.status().await.unwrap();
    let call = within(chat.calls.recv())
      .await
      .expect("the compactor summarizes the newest message the turn waits for");
    call.send(format!("line {id}")).unwrap();
    chat.second.append(Kind::User, &long(id + 1)).await.unwrap();
    writeln!(lines, "{id}+1|line {id}").unwrap();
    assert_eq!(
      within(view).await.unwrap(),
      RenderedView {
        messages: id + 1,
        text: format!("<chat>\n{lines}</chat>"),
      }
    );
  }
}

#[test]
fn a_commit_keeps_runtime_files_and_the_view_cache_out() {
  let dir = tempfile::tempdir().unwrap();
  let git = |args: &[&str]| {
    let output = std::process::Command::new("git")
      .arg("-C")
      .arg(dir.path())
      .arg("-c")
      .arg("commit.gpgsign=false")
      .args(args)
      .output()
      .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
  };
  git(&["init", "-q"]);
  git(&["config", "user.name", "eukhe test"]);
  git(&["config", "user.email", "test@eukhe.invalid"]);
  std::fs::write(dir.path().join(".gitignore"), "lock\nlock.lock/\n").unwrap();
  std::fs::create_dir(dir.path().join("main")).unwrap();
  std::fs::write(dir.path().join("main/2026-10-05.jsonl"), "{}\n").unwrap();
  std::fs::write(dir.path().join(VIEW_FILE), "[[0,0]]").unwrap();
  git(&["add", VIEW_FILE]);
  git(&["commit", "-q", "-m", "an old chat"]);
  std::fs::write(dir.path().join(".view.json.tmp"), "[").unwrap();
  std::fs::write(dir.path().join("prompt.json"), "{}").unwrap();
  commit(dir.path(), &dir.path().join(".git")).unwrap();
  assert_eq!(
    (
      std::fs::read_to_string(dir.path().join(".gitignore")).unwrap(),
      git(&["ls-files"]),
    ),
    (
      "lock\nlock.lock/\n.*.tmp\nprompt.json\nview.json\n".to_string(),
      ".gitignore\nmain/2026-10-05.jsonl\n".to_string(),
    )
  );
}

fn no_model() -> Arc<Scripted> {
  Scripted::with(Vec::new())
}

type RequestShape = (Option<String>, Vec<String>, Vec<(String, bool)>);

fn request_texts(context: &Context) -> impl Iterator<Item = (&str, bool)> {
  let [Message::User(user)] = context.messages.as_slice() else {
    panic!("a first compactor request is one user message")
  };
  let UserContent::Blocks(blocks) = &user.content else {
    panic!("a compactor request separates its view and task")
  };
  blocks.iter().map(|block| {
    let UserContentBlock::Text(text) = block else {
      panic!("a compactor request holds text only")
    };
    (text.text.as_ref(), text.cache_breakpoint.is_some())
  })
}

fn request_shape(context: &Context) -> RequestShape {
  let texts = request_texts(context)
    .map(|(text, marked)| (text.to_string(), marked))
    .collect();
  let tools = context
    .tools
    .iter()
    .flatten()
    .map(|tool| tool.name.clone())
    .collect();
  (context.system_prompt.clone(), tools, texts)
}

#[tokio::test]
async fn short_messages_are_their_own_lines() {
  let dir = tempfile::tempdir().unwrap();
  let summarizer = no_model();
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  assert!(memory.owns().await);
  assert_eq!(memory.append(Kind::User, "hello").await.unwrap(), 0);
  assert_eq!(memory.append(Kind::Eukhe, "hi\nthere").await.unwrap(), 1);
  assert_eq!(
    memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap(),
    RenderedView {
      messages: 2,
      text: "<chat>\n0+1|user: hello\n1+1|eukhe: hi there\n</chat>".to_string(),
    }
  );
  assert_eq!(
    [
      memory.zoom(1, 1).await.unwrap().text,
      memory.zoom(0, 2).await.unwrap().text,
      memory.zoom(0, 4).await.unwrap().text,
    ],
    [
      "1+0|eukhe: hi\nthere",
      "0+1|user: hello\n1+1|eukhe: hi there",
      "No line 0+4.",
    ]
  );
  assert_eq!(
    memory.status().await.unwrap(),
    MemoryStatus {
      messages: 2,
      nodes: 3,
      view_lines: 2,
      view_bytes: ("user: hello".len() + "eukhe: hi\nthere".len()) as u64,
      unsummarized: 0,
      running: 0,
      last_error: None,
    }
  );
  assert_eq!(summarizer.requests(), Vec::new());
}

#[tokio::test]
async fn compactions_send_their_own_prompt_and_see_built_lines_only() {
  let dir = tempfile::tempdir().unwrap();
  let first = format!("echo: first, {}", "a".repeat(287));
  let second = format!("echo: second, {}", "b".repeat(286));
  let summarizer = Scripted::with(vec![
    Ok(reply(&first)),
    Ok(reply(&second)),
    Ok(reply("echo: both listings")),
  ]);
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  let long = |c: &str| c.repeat(NODE);
  memory
    .import(vec![echo(long("x")), echo(long("y\n"))])
    .await
    .unwrap();
  let rendered = settled_text(&memory).await;
  let mut requests: Vec<RequestShape> = summarizer
    .requested(3)
    .await
    .iter()
    .map(request_shape)
    .collect();
  requests[..2].sort();
  let shape = |texts: Vec<(String, bool)>| {
    (
      Some(crate::session::memory::prompts::compactor_system_prompt()),
      Vec::new(),
      texts,
    )
  };
  let (line_0, line_1) = (
    memory.zoom(0, 2).await.unwrap().text,
    rendered.lines().nth(2).unwrap().to_string(),
  );
  let built: Vec<&str> = line_0
    .lines()
    .map(|line| line.split_once('|').unwrap().1)
    .collect();
  assert_eq!(
    (requests, line_1),
    (
      vec![
        shape(vec![
          ("<chat>\n</chat>".to_string(), false),
          (compress_task(0, &format!("echo: {}", long("x"))), true),
        ]),
        shape(vec![
          ("<chat>\n</chat>".to_string(), false),
          (compress_task(1, &format!("echo: {}", long("y\n"))), true),
        ]),
        shape(vec![
          (
            format!("<chat>\n0+1|{}\n1+1|{}\n</chat>", built[0], built[1]),
            false
          ),
          (merge_task("0+1", "1+1", (0, 1), (built[0], built[1])), true),
        ]),
      ],
      format!("1+1|{}", built[1])
    )
  );
  assert_eq!(
    memory.zoom(1, 1).await.unwrap().text,
    format!("1+0|echo: {}", long("y\n"))
  );
}

#[tokio::test]
async fn dates_read_as_local_date_and_time() {
  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  let item = |date: &str| ImportItem {
    kind: Kind::User,
    text: "m".to_string(),
    date: date.to_string(),
  };
  memory
    .import(vec![
      item("2026-10-05T09:32:11.123+02:00"),
      item("2026-10-05T07:32:11Z"),
      item("2026-08-03"),
    ])
    .await
    .unwrap();
  let mut dates = Vec::new();
  for id in 0..4 {
    dates.push(memory.date(id).await.unwrap());
  }
  assert_eq!(
    dates,
    [
      "2026-10-05 09:32:11 +02:00",
      "2026-10-05 07:32:11 +00:00",
      "2026-08-03",
      "No message 3.",
    ]
  );
}

#[tokio::test]
async fn deleting_the_saved_view_reproduces_the_identical_view() {
  let dir = tempfile::tempdir().unwrap();
  {
    let memory = Memory::open(dir.path(), no_model()).await.unwrap();
    for i in 0..5 {
      memory.append(Kind::User, &format!("m{i}")).await.unwrap();
    }
    memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  }
  std::fs::write(dir.path().join(VIEW_FILE), "[[2,0],[0,4]]").unwrap();
  let imported = {
    let memory = Memory::open(dir.path(), no_model()).await.unwrap();
    assert_eq!(memory.append(Kind::User, "m5").await.unwrap(), 5);
    settled_text(&memory).await
  };
  let cached = std::fs::read_to_string(dir.path().join(VIEW_FILE)).unwrap();
  std::fs::remove_file(dir.path().join(VIEW_FILE)).unwrap();
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  assert_eq!(
    (
      imported.clone(),
      memory.render().await.unwrap().text,
      std::fs::read_to_string(dir.path().join(VIEW_FILE)).unwrap(),
    ),
    (
      "<chat>\n0+4|user: m0 user: m1 user: m2 user: m3\n4+1|user: m4\n5+1|user: m5\n</chat>"
        .to_string(),
      imported,
      cached,
    )
  );
}

async fn owner_and_client(dir: &std::path::Path) -> (Memory, Memory) {
  let owner = Memory::open(dir, no_model()).await.unwrap();
  let client = Memory::open(dir, no_model()).await.unwrap();
  assert_eq!((owner.owns().await, client.owns().await), (true, false));
  (owner, client)
}

#[tokio::test]
async fn subscribers_see_the_lines_each_step_builds() {
  let dir = tempfile::tempdir().unwrap();
  let (owner, client) = owner_and_client(dir.path()).await;
  let mut local = owner.subscribe().await.unwrap();
  let mut remote = client.subscribe().await.unwrap();
  owner.append(Kind::User, "hello").await.unwrap();
  client.append(Kind::Eukhe, "hi").await.unwrap();
  client.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  let line = |id, count, text: &str| MemoryLine {
    id,
    count,
    text: text.to_string(),
  };
  let expected = MemoryUpdate::Summarized {
    lines: vec![
      line(0, 1, "user: hello"),
      line(1, 1, "eukhe: hi"),
      line(0, 2, "user: hello\neukhe: hi"),
    ],
    view_bytes: 20,
  };
  assert_eq!(
    [
      within(local.next()).await.unwrap(),
      within(remote.next()).await.unwrap()
    ],
    [expected.clone(), expected]
  );
}

#[tokio::test]
async fn a_second_handle_is_a_client_and_takes_over() {
  let dir = tempfile::tempdir().unwrap();
  let (owner, client) = owner_and_client(dir.path()).await;
  assert_eq!(
    client.append(Kind::User, "from the client").await.unwrap(),
    0
  );
  assert_eq!(
    settled_text(&owner).await,
    "<chat>\n0+1|user: from the client\n</chat>"
  );
  check_takeover(owner, client).await;
}

async fn check_takeover(owner: Memory, client: Memory) {
  drop(owner);
  assert_eq!(
    client.append(Kind::User, "after the owner").await.unwrap(),
    1
  );
  assert!(client.owns().await);
  assert_eq!(
    settled_text(&client).await,
    "<chat>\n0+1|user: from the client\n1+1|user: after the owner\n</chat>"
  );
}

#[tokio::test(flavor = "current_thread")]
async fn dropping_the_last_owner_releases_the_listener_before_yielding() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let (owner, client) = owner_and_client(dir.path()).await;
  assert_eq!(client.append(Kind::User, "before release").await?, 0);
  drop(owner);
  let probe = eukhe_platform::transport::connect_blocking(
    &dir.path().join("lock"),
    eukhe_bend::rules::server_peer::PEER_RULES,
  );
  assert!(matches!(
    probe,
    Err(error) if matches!(
      error.kind(),
      std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
    )
  ));
  let replacement = Memory::open(dir.path(), no_model()).await?;
  assert!(replacement.owns().await);
  assert_eq!(client.append(Kind::User, "after release").await?, 1);
  assert_eq!(replacement.status().await?.messages, 2);
  Ok(())
}

#[cfg(unix)]
fn leave_stale_socket(path: &std::path::Path) {
  let dead = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None).unwrap();
  dead.bind(&socket2::SockAddr::unix(path).unwrap()).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_stale_socket_is_taken_over() {
  let dir = tempfile::tempdir().unwrap();
  let lock = dir.path().join("lock");
  leave_stale_socket(&lock);
  assert!(lock.exists());
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  assert!(memory.owns().await);
}

fn long_chat_dir() -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
  let root = tempfile::tempdir().unwrap();
  let dir = root
    .path()
    .join("d".repeat(60))
    .join("e".repeat(60))
    .join("sessions")
    .join("0123456789abcdef0123456789abcdef");
  assert!(dir.join("lock").as_os_str().len() > 108);
  let agent = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
  std::env::set_var(eukhe_platform::dirs::ENV_AGENT_DIR, agent.path());
  (root, agent, dir)
}

#[tokio::test]
async fn a_chat_with_a_long_lock_path_has_one_reachable_owner() {
  let (_root, agent, dir) = long_chat_dir();
  let (owner, client) = owner_and_client(&dir).await;
  assert_eq!(
    std::fs::read_link(dir.join("lock"))
      .unwrap()
      .parent()
      .map(std::path::Path::to_path_buf),
    Some(agent.path().join("run").join("sock"))
  );
  assert_eq!(
    client.append(Kind::User, "from the client").await.unwrap(),
    0
  );
  check_takeover(owner, client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_long_lock_linking_to_a_stale_socket_is_taken_over() {
  let (_root, tmp, dir) = long_chat_dir();
  std::fs::create_dir_all(&dir).unwrap();
  let endpoint = tmp.path().join("dead");
  leave_stale_socket(&endpoint);
  std::os::unix::fs::symlink(&endpoint, dir.join("lock")).unwrap();
  let memory = Memory::open(&dir, no_model()).await.unwrap();
  assert!(memory.owns().await);
}

#[tokio::test]
async fn a_resent_append_is_written_once() {
  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  let append = |dedupe| Request::Append {
    kind: Kind::User,
    text: "once".to_string(),
    date: "2026-10-05T09:00:00.000+02:00".to_string(),
    dedupe,
    key: None,
    images: Vec::new(),
  };
  let mut replies = Vec::new();
  for dedupe in [false, true, false] {
    replies.push(memory.request(append(dedupe)).await.unwrap());
  }
  assert_eq!(
    replies,
    [
      Reply::Appended { id: 0 },
      Reply::Appended { id: 0 },
      Reply::Appended { id: 1 },
    ]
  );
}

#[tokio::test]
async fn a_keyed_append_is_written_once_across_owner_restarts() {
  async fn keyed(memory: &Memory, kind: Kind, text: &str, scope: &str, seq: u64) -> KeyedAppend {
    let key = AppendKey {
      scope: scope.to_string(),
      seq,
    };
    memory
      .append_keyed(kind, text, Vec::new(), key)
      .await
      .unwrap()
  }

  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  assert_eq!(
    [
      keyed(&memory, Kind::User, "a", "s", 0).await,
      keyed(&memory, Kind::Eukhe, "b", "s", 1).await,
      KeyedAppend::Written(memory.append(Kind::User, "unkeyed").await.unwrap()),
      keyed(&memory, Kind::User, "a", "s", 0).await,
    ],
    [
      KeyedAppend::Written(0),
      KeyedAppend::Written(1),
      KeyedAppend::Written(2),
      KeyedAppend::AlreadyLogged(1),
    ]
  );
  drop(memory);
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  assert_eq!(
    [
      keyed(&memory, Kind::User, "a", "s", 0).await,
      keyed(&memory, Kind::Eukhe, "b", "s", 1).await,
      keyed(&memory, Kind::Echo, "c", "s", 2).await,
      keyed(&memory, Kind::User, "a", "t", 0).await,
    ],
    [
      KeyedAppend::AlreadyLogged(1),
      KeyedAppend::AlreadyLogged(1),
      KeyedAppend::Written(3),
      KeyedAppend::Written(4),
    ]
  );
  assert_eq!(memory.status().await.unwrap().messages, 5);
}

#[tokio::test]
async fn a_message_zoomed_whole_comes_with_its_images() {
  let dir = tempfile::tempdir().unwrap();
  let image = |data: &str| ImageContent {
    data: data.to_string(),
    mime_type: "image/png".to_string(),
  };
  let key = |seq| AppendKey {
    scope: "s".to_string(),
    seq,
  };
  {
    let memory = Memory::open(dir.path(), no_model()).await.unwrap();
    memory.append(Kind::User, "before images").await.unwrap();
    memory
      .append_keyed(
        Kind::User,
        "look\n[image: image/png]\n[image: image/png]",
        vec![image("AAAA"), image("BBBB")],
        key(0),
      )
      .await
      .unwrap();
    memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  }
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  assert_eq!(
    [
      memory.zoom(0, 1).await.unwrap(),
      memory.zoom(1, 1).await.unwrap(),
      memory.zoom(0, 2).await.unwrap(),
    ],
    [
      Zoomed {
        text: "0+0|user: before images".to_string(),
        images: Vec::new(),
      },
      Zoomed {
        text: "1+0|user: look\n[image: image/png]\n[image: image/png]".to_string(),
        images: vec![image("AAAA"), image("BBBB")],
      },
      Zoomed {
        text: "0+1|user: before images\n1+1|user: look [image: image/png] [image: image/png]"
          .to_string(),
        images: Vec::new(),
      },
    ]
  );
}

#[tokio::test]
async fn images_of_an_unlogged_message_never_reach_the_next_one() {
  let dir = tempfile::tempdir().unwrap();
  crate::session::memory::saved::save_images(
    dir.path(),
    0,
    &[ImageContent {
      data: "AAAA".to_string(),
      mime_type: "image/png".to_string(),
    }],
  )
  .unwrap();
  let memory = Memory::open(dir.path(), no_model()).await.unwrap();
  memory.append(Kind::User, "no image").await.unwrap();
  assert_eq!(
    memory.zoom(0, 1).await.unwrap(),
    Zoomed {
      text: "0+0|user: no image".to_string(),
      images: Vec::new(),
    }
  );
}

#[tokio::test(start_paused = true)]
async fn a_failed_node_is_tried_again_only_for_a_waiting_turn() {
  let dir = tempfile::tempdir().unwrap();
  let summarizer = Scripted::with(vec![
    Err(anyhow::anyhow!("overloaded")),
    Err(anyhow::anyhow!("overloaded")),
    Ok(reply("echo: recovered")),
  ]);
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  memory.append(Kind::Echo, &"y".repeat(NODE)).await.unwrap();
  let turn = wait_for_the_view(&memory);
  summarizer.requested(1).await;
  turn.abort();
  let failed = memory.status().await.unwrap();
  tokio::time::sleep(RETRY * 3).await;
  memory.status().await.unwrap();
  tokio::task::yield_now().await;
  assert_eq!(
    (summarizer.requests().len(), failed),
    (
      1,
      MemoryStatus {
        messages: 1,
        nodes: 0,
        view_lines: 1,
        view_bytes: PLACEHOLDER.len() as u64,
        unsummarized: 1,
        running: 1,
        last_error: Some("overloaded".to_string()),
      }
    )
  );
  let asked = tokio::time::Instant::now();
  assert_eq!(
    settled_text(&memory).await,
    "<chat>\n0+1|echo: recovered\n</chat>"
  );
  let times = summarizer.times();
  assert_eq!(
    (times.len(), times[1] == asked, times[2] - times[1]),
    (3, true, RETRY)
  );
  assert_eq!(memory.status().await.unwrap().last_error, None);
}

#[tokio::test]
async fn a_stopped_owner_drops_its_running_compactor_calls() {
  let dir = tempfile::tempdir().unwrap();
  let (calls, mut asked) = mpsc::unbounded_channel();
  let owner = Memory::open(dir.path(), Arc::new(Gated { calls }))
    .await
    .unwrap();
  let client = Memory::open(dir.path(), no_model()).await.unwrap();
  owner.append(Kind::User, &long(0)).await.unwrap();
  let _turn = wait_for_the_view(&client);
  let mut call = within(asked.recv())
    .await
    .expect("the compactor asks the model");
  drop(owner);
  within(call.closed()).await;
}

async fn append_echo(memory: &Memory, text: &str) -> String {
  memory.append(Kind::Echo, text).await.unwrap();
  let message = format!("echo: {text}");
  format!("<chat>\n0+1|{}\n</chat>", cut(&message))
}

#[tokio::test(start_paused = true)]
async fn a_node_that_keeps_failing_is_built_from_its_input() {
  let dir = tempfile::tempdir().unwrap();
  let summarizer = Scripted::with(vec![
    Err(anyhow::anyhow!("overloaded")),
    Err(anyhow::anyhow!("overloaded")),
    Err(anyhow::anyhow!("overloaded")),
  ]);
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  let expected = append_echo(&memory, &"y".repeat(NODE)).await;
  assert_eq!(settled_text(&memory).await, expected);
  assert_eq!(memory.render().await.unwrap().text, expected);
  assert_eq!(summarizer.requests().len(), 3);
  assert_eq!(memory.status().await.unwrap().last_error, None);
}

struct LosesTheLog {
  calls: std::sync::atomic::AtomicU32,
  log: std::path::PathBuf,
}

impl Summarizer for LosesTheLog {
  fn complete(&self, _context: Context, _started: ResponseStarted) -> SummarizerFuture {
    let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if call == FAILURES {
      std::fs::rename(&self.log, self.log.with_extension("gone")).unwrap();
    }
    Box::pin(async { Err(anyhow::anyhow!("overloaded")) })
  }
}

#[tokio::test(start_paused = true)]
async fn the_failure_cap_reads_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let summarizer = Arc::new(LosesTheLog {
    calls: std::sync::atomic::AtomicU32::new(0),
    log: dir.path().join("main"),
  });
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  let expected = append_echo(&memory, &"y".repeat(NODE)).await;
  assert_eq!(settled_text(&memory).await, expected);
  assert_eq!(
    summarizer.calls.load(std::sync::atomic::Ordering::SeqCst),
    FAILURES
  );
}

fn address(line: &str) -> (u64, u64) {
  let (id, count) = line.split_once('|').unwrap().0.split_once('+').unwrap();
  (id.parse().unwrap(), count.parse().unwrap())
}

fn check_history(view: &RenderedView) {
  assert!(view.text.len() <= 128_000);
  assert!(!view.text.contains(PLACEHOLDER));
  let mut lines = view.text.lines();
  assert_eq!(lines.next(), Some("<chat>"));
  assert_eq!(lines.next_back(), Some("</chat>"));
  let mut end = 0;
  for line in lines {
    let (id, count) = address(line);
    assert_eq!(id, end);
    assert!(count.is_power_of_two() && id.is_multiple_of(count));
    end += count;
  }
  assert_eq!(end, view.messages);
}

#[tokio::test]
async fn a_turn_gets_the_view_by_its_deadline_when_the_model_never_answers() {
  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), Arc::new(Silent)).await.unwrap();
  let trip = format!("Japan: {} stay in Beppu", "y".repeat(NODE));
  let expected = append_echo(&memory, &trip).await;
  let deadline = Duration::from_millis(200);
  let asked = std::time::Instant::now();
  let view = within(memory.settled_history(deadline, 0)).await.unwrap();
  assert!(asked.elapsed() >= deadline);
  assert_eq!(view.text, expected);
  assert_eq!(
    memory.render().await.unwrap().text,
    format!("<chat>\n0+1|{PLACEHOLDER}\n</chat>")
  );

  memory
    .import((1..=256).map(|id| echo(long(id))).collect())
    .await
    .unwrap();
  for end in [248, 257] {
    let view = within(memory.settled_history(Duration::ZERO, 257 - end))
      .await
      .unwrap();
    assert_eq!(view.messages, end);
    check_history(&view);
    assert!(view.text.contains(&format!("message {}:", end - 1)));
    assert!(!view.text.contains("Beppu"));

    let japan = |text: &str| {
      let line = text.lines().find(|line| line.contains("Japan")).unwrap();
      address(line)
    };
    let (id, mut count) = japan(&view.text);
    assert!(count > 1);
    while count > 1 {
      let children = memory.zoom(id, count).await.unwrap();
      count /= 2;
      assert_eq!(japan(&children.text), (id, count));
    }
    assert_eq!(
      memory.zoom(id, count).await.unwrap().text,
      format!("0+0|echo: {trip}")
    );
  }
}

#[tokio::test(start_paused = true)]
async fn an_empty_reply_still_gives_a_line_that_fits() {
  let dir = tempfile::tempdir().unwrap();
  let summarizer = Scripted::with(vec![Ok(thinking_only())]);
  let memory = Memory::open(dir.path(), summarizer.clone()).await.unwrap();
  let expected = append_echo(&memory, &"y".repeat(NODE)).await;
  assert_eq!(settled_text(&memory).await, expected);
  assert_eq!(summarizer.requests().len(), 1);
}

struct OneSlot {
  slot: Arc<tokio::sync::Semaphore>,
  calls: mpsc::UnboundedSender<bool>,
}

fn leaf() -> String {
  "l".repeat(NODE / 2 + 1)
}

impl Summarizer for OneSlot {
  fn complete(&self, context: Context, mut started: ResponseStarted) -> SummarizerFuture {
    let merge = request_texts(&context).any(|(text, _)| text.starts_with("Compaction: merge"));
    let _ = self.calls.send(merge);
    let slot = Arc::clone(&self.slot);
    Box::pin(async move {
      let _slot = slot.acquire_owned().await?;
      started.signal();
      if merge {
        std::future::pending::<()>().await;
      }
      Ok(reply(&leaf()))
    })
  }
}

#[tokio::test]
async fn a_waiting_turn_stops_a_merge_that_holds_the_slot() {
  let dir = tempfile::tempdir().unwrap();
  let (calls, mut asked) = mpsc::unbounded_channel();
  let memory = Memory::open(
    dir.path(),
    Arc::new(OneSlot {
      slot: Arc::new(tokio::sync::Semaphore::new(1)),
      calls,
    }),
  )
  .await
  .unwrap();
  memory.append(Kind::User, &long(0)).await.unwrap();
  memory.append(Kind::User, &long(1)).await.unwrap();
  within(memory.settled_history(Duration::from_secs(3600), 0))
    .await
    .unwrap();
  let mut kinds = Vec::new();
  for _ in 0..3 {
    kinds.push(within(asked.recv()).await.unwrap());
  }
  memory.append(Kind::User, &long(2)).await.unwrap();
  let view = within(memory.settled_history(Duration::from_secs(3600), 0))
    .await
    .unwrap()
    .text;
  for _ in 0..2 {
    kinds.push(within(asked.recv()).await.unwrap());
  }
  assert_eq!(
    (view, kinds, memory.status().await.unwrap().last_error),
    (
      format!("<chat>\n0+1|{0}\n1+1|{0}\n2+1|{0}\n</chat>", leaf()),
      vec![false, false, true, false, true],
      None
    )
  );
}

#[tokio::test]
async fn a_huge_settle_timeout_does_not_overflow_the_reply_deadline() {
  let deadline = Some(
    Request::SettledRender {
      within_ms: u64::MAX,
      verbatim: 0,
    }
    .reply_deadline(),
  );
  assert_eq!(super::answered(deadline, async { 7 }).await.unwrap(), 7);
}

fn line(n: u64) -> String {
  format!("{n:06} {}", "l".repeat(NODE - 64))
}

type Steps = Arc<tokio::sync::watch::Sender<u64>>;

fn step(steps: &Steps) {
  steps.send_modify(|count| *count += 1);
}

async fn unless_stalled<F: Future>(
  steps: &mut tokio::sync::watch::Receiver<u64>,
  future: F,
) -> F::Output {
  tokio::pin!(future);
  loop {
    tokio::select! {
        output = &mut future => return output,
        stepped = tokio::time::timeout(Duration::from_secs(30), steps.changed()) => {
            stepped
                .expect("the chat takes a step")
                .expect("the steps are counted");
        }
    }
  }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn turns_wait_while_calls_finish_in_any_order() {
  let Chat {
    owner,
    first,
    second,
    mut calls,
    dir,
  } = open().await;
  let mut updates = owner.subscribe().await.unwrap();
  let (steps, mut stepped) = tokio::sync::watch::channel(0);
  let steps: Steps = Arc::new(steps);
  let mut built = owner.subscribe().await.unwrap();
  let builds = {
    let steps = Arc::clone(&steps);
    tokio::spawn(async move {
      while built.next().await.is_ok() {
        step(&steps);
      }
    })
  };
  let answers = tokio::spawn(async move {
    let mut n = 0;
    while let Some(call) = calls.recv().await {
      let mut burst = vec![call];
      while let Ok(call) = calls.try_recv() {
        burst.push(call);
      }
      for call in burst.into_iter().rev() {
        let _ = call.send(line(n));
        n += 1;
      }
    }
  });
  let appender = |memory: Memory, from: u64| {
    let steps = Arc::clone(&steps);
    tokio::spawn(async move {
      for id in 0..120 {
        memory
          .append(Kind::User, &long(from * 1000 + id))
          .await
          .unwrap();
        step(&steps);
      }
    })
  };
  let turn = |memory: Memory| {
    let steps = Arc::clone(&steps);
    tokio::spawn(async move {
      let mut views = Vec::new();
      for _ in 0..8 {
        views.push(
          memory
            .settled_history(Duration::from_secs(3600), 0)
            .await
            .unwrap(),
        );
        step(&steps);
      }
      views
    })
  };
  let writers = [
    appender(owner.clone(), 0),
    appender(first.clone(), 1),
    appender(second.clone(), 2),
  ];
  let turns = [turn(first.clone()), turn(second.clone())];
  for writer in writers {
    unless_stalled(&mut stepped, writer).await.unwrap();
  }
  let mut views = Vec::new();
  for turn in turns {
    views.extend(unless_stalled(&mut stepped, turn).await.unwrap());
  }
  unless_stalled(
    &mut stepped,
    owner.settled_history(Duration::from_secs(3600), 0),
  )
  .await
  .unwrap();
  loop {
    let update = unless_stalled(&mut stepped, updates.next()).await.unwrap();
    let merge_built = match update {
      MemoryUpdate::Summarized { lines, .. } => lines.iter().any(|line| line.count > 1),
      MemoryUpdate::Merged { .. } | MemoryUpdate::Retrieved { .. } | MemoryUpdate::Quiesced => {
        false
      }
    };
    if merge_built {
      break;
    }
  }
  owner.append(Kind::User, &long(9999)).await.unwrap();
  let last = unless_stalled(
    &mut stepped,
    owner.settled_history(Duration::from_secs(3600), 0),
  )
  .await
  .unwrap();
  check_history(&last);
  let status = owner.status().await.unwrap();
  builds.abort();
  let _ = builds.await;
  drop((owner, first, second));
  std::fs::remove_file(dir.path().join(VIEW_FILE)).unwrap();
  let reloaded = Memory::open(dir.path(), no_model()).await.unwrap();
  let unsettled: Vec<&RenderedView> = views
    .iter()
    .filter(|view| view.text.contains(PLACEHOLDER))
    .collect();
  assert_eq!(
    (
      unsettled,
      last.messages,
      status.view_lines < status.messages,
      reloaded.render().await.unwrap(),
    ),
    (Vec::new(), 361, true, last)
  );
  answers.abort();
}
