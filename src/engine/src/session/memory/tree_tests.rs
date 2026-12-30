use eukhe_types::daemon::{
  MemoryKindCount, MemoryTreeLevel, MemoryTreeMessage, MemoryTreeNode, MemoryZoom,
};

use crate::session::memory::compactor::tests::Scripted;
use crate::session::memory::service::ImportItem;
use crate::session::memory::{Kind, Memory, SETTLE_TIMEOUT};

fn kinds(pairs: &[(&str, u64)]) -> Vec<MemoryKindCount> {
  pairs
    .iter()
    .map(|(kind, count)| MemoryKindCount {
      kind: (*kind).to_string(),
      count: *count,
    })
    .collect()
}

/// The view level lists every view line dated and labelled; a line
/// opens into its two halves, a one-message line into the message,
/// and a bad line answers `NoLine`.
#[tokio::test]
async fn levels_open_down_to_the_message() {
  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), Scripted::with(Vec::new()))
    .await
    .unwrap();
  let item = |kind: Kind, text: &str, date: &str| ImportItem {
    kind,
    text: text.to_string(),
    date: date.to_string(),
  };
  memory
    .import(vec![
      item(Kind::User, "hi", "2026-10-01T09:00:00.000+02:00"),
      item(Kind::Eukhe, "hello", "2026-10-01T09:00:05.000+02:00"),
      item(Kind::User, "list files", "2026-10-02T10:00:00.000+02:00"),
    ])
    .await
    .unwrap();
  // Short messages are their own lines: settled once built.
  memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();

  let node = |id: u64, text: &str, kind: &str, date: &str| MemoryTreeNode {
    id,
    count: 1,
    first_date: date.to_string(),
    last_date: date.to_string(),
    kinds: kinds(&[(kind, 1)]),
    summary: Some(text.to_string()),
  };
  assert_eq!(
    memory.tree(None).await.unwrap(),
    MemoryTreeLevel::Lines {
      nodes: vec![
        node(0, "user: hi", "user", "2026-10-01T09:00:00.000+02:00"),
        node(1, "eukhe: hello", "eukhe", "2026-10-01T09:00:05.000+02:00"),
        node(
          2,
          "user: list files",
          "user",
          "2026-10-02T10:00:00.000+02:00"
        ),
      ]
    }
  );
  assert_eq!(
    memory
      .tree(Some(MemoryZoom { id: 0, count: 2 }))
      .await
      .unwrap(),
    MemoryTreeLevel::Lines {
      nodes: vec![
        node(0, "user: hi", "user", "2026-10-01T09:00:00.000+02:00"),
        node(1, "eukhe: hello", "eukhe", "2026-10-01T09:00:05.000+02:00"),
      ]
    }
  );
  assert_eq!(
    memory
      .tree(Some(MemoryZoom { id: 2, count: 1 }))
      .await
      .unwrap(),
    MemoryTreeLevel::Message {
      message: MemoryTreeMessage {
        id: 2,
        kind: "user".to_string(),
        date: "2026-10-02T10:00:00.000+02:00".to_string(),
        text: "list files".to_string(),
      }
    }
  );
  for bad in [(1, 2), (0, 3), (2, 2), (4, 1)] {
    assert_eq!(
      memory
        .tree(Some(MemoryZoom {
          id: bad.0,
          count: bad.1
        }))
        .await
        .unwrap(),
      MemoryTreeLevel::NoLine,
      "{bad:?}"
    );
  }
}

/// A wide line counts its kinds, most frequent first (ties by name),
/// spans the dates of its first and last message, and carries its
/// (here free) merged summary.
#[tokio::test]
async fn wide_lines_count_kinds_and_span_dates() {
  let dir = tempfile::tempdir().unwrap();
  let memory = Memory::open(dir.path(), Scripted::with(Vec::new()))
    .await
    .unwrap();
  let messages = [
    (Kind::User, "a"),
    (Kind::Tool, "t1"),
    (Kind::Echo, "e1"),
    (Kind::Tool, "t2"),
    (Kind::Eukhe, "b"),
    (Kind::User, "c"),
    (Kind::User, "d"),
    (Kind::Work, "[W] done"),
  ];
  memory
    .import(
      messages
        .iter()
        .enumerate()
        .map(|(at, (kind, text))| ImportItem {
          kind: *kind,
          text: (*text).to_string(),
          date: format!("2026-10-0{}T09:00:00.000+02:00", at + 1),
        })
        .collect(),
    )
    .await
    .unwrap();
  memory.settled_history(SETTLE_TIMEOUT, 0).await.unwrap();
  assert_eq!(
    memory
      .tree(Some(MemoryZoom { id: 0, count: 8 }))
      .await
      .unwrap(),
    MemoryTreeLevel::Lines {
      nodes: vec![
        MemoryTreeNode {
          id: 0,
          count: 4,
          first_date: "2026-10-01T09:00:00.000+02:00".to_string(),
          last_date: "2026-10-04T09:00:00.000+02:00".to_string(),
          kinds: kinds(&[("tool", 2), ("echo", 1), ("user", 1)]),
          summary: Some("user: a\ntool: t1\necho: e1\ntool: t2".to_string()),
        },
        MemoryTreeNode {
          id: 4,
          count: 4,
          first_date: "2026-10-05T09:00:00.000+02:00".to_string(),
          last_date: "2026-10-08T09:00:00.000+02:00".to_string(),
          kinds: kinds(&[("user", 2), ("eukhe", 1), ("work", 1)]),
          summary: Some("eukhe: b\nuser: c\nuser: d\nwork: [W] done".to_string()),
        },
      ]
    }
  );
}
