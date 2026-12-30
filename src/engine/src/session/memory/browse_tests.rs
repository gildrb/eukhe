use super::*;
use crate::session::memory::compactor::tests::Scripted;
use crate::session::memory::{Kind, Memory, SETTLE_TIMEOUT};

/// A reader gets the live owner's view when one answers, else the saved
/// one; the page holds the view, ROOT and each tree level.
#[tokio::test]
async fn readers_see_the_live_view_or_the_saved_one() {
  let dir = tempfile::tempdir().unwrap();
  let pages = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), Scripted::with(Vec::new()))
    .await
    .unwrap();
  memory.append(Kind::User, "hello <you>").await.unwrap();
  memory.append(Kind::Eukhe, "hi").await.unwrap();
  let rendered = memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  let live = read_view(dir.path()).await.unwrap();
  assert_eq!(
    live,
    ReadView {
      text: rendered.text,
      messages: 2,
      summaries: 3,
      view_lines: 2,
      view_bytes: ("user: hello <you>".len() + "eukhe: hi".len()) as u64,
      unsummarized: 0,
      live: true,
    }
  );
  drop(memory);
  let saved = read_view(dir.path()).await.unwrap();
  assert_eq!(
    saved,
    ReadView {
      live: false,
      ..live
    }
  );
  let out = pages.path().join("memory.html");
  let summary = write_browse_page(dir.path(), &out).await.unwrap();
  assert_eq!(
    summary,
    BrowseSummary {
      messages: 2,
      nodes: 3,
      view_lines: 2,
      live_view: false,
    }
  );
  let html = std::fs::read_to_string(&out).unwrap();
  for expected in [
    "<h2>View</h2>",
    "<h2>ROOT</h2>",
    "<h2>Level 0 (1 messages per line)</h2>",
    "<h2>Level 1 (2 messages per line)</h2>",
    "<td class=m>0+2</td>",
    "<pre>user: hello &lt;you&gt;\neukhe: hi</pre>",
  ] {
    assert!(html.contains(expected), "{expected} in {html}");
  }
}
