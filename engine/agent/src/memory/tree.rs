use std::collections::BTreeMap;

use eukhe_types::daemon::{
  MemoryKindCount, MemoryTreeLevel, MemoryTreeMessage, MemoryTreeNode, MemoryZoom,
};

use super::chat::Chat;
use super::store::Store;
use super::view::{NodeTexts, Part};

/// # Errors
pub(crate) fn level(
  chat: &Chat,
  store: &Store,
  node: Option<MemoryZoom>,
) -> anyhow::Result<MemoryTreeLevel> {
  let Some(MemoryZoom { id, count }) = node else {
    return Ok(MemoryTreeLevel::Lines {
      nodes: chat
        .view()
        .parts()
        .iter()
        .map(|part| tree_node(chat, *part))
        .collect(),
    });
  };
  let Some(part) = Part::at(id, count, chat.total()) else {
    return Ok(MemoryTreeLevel::NoLine);
  };
  if count == 1 {
    let (meta, record) = store.read_indexed(chat, id)?;
    return Ok(MemoryTreeLevel::Message {
      message: MemoryTreeMessage {
        id,
        kind: record.kind.as_str().to_string(),
        date: meta.date.clone(),
        text: record.text,
      },
    });
  }
  Ok(MemoryTreeLevel::Lines {
    nodes: part.children().map(|child| tree_node(chat, child)).into(),
  })
}

fn tree_node(chat: &Chat, part: Part) -> MemoryTreeNode {
  let (first_date, last_date) = chat.dates(part);
  let mut kinds: BTreeMap<&'static str, u64> = BTreeMap::new();
  for meta in &chat.messages()[part.start() as usize..part.end() as usize] {
    *kinds.entry(meta.kind.as_str()).or_default() += 1;
  }
  let mut kinds: Vec<MemoryKindCount> = kinds
    .into_iter()
    .map(|(kind, count)| MemoryKindCount {
      kind: kind.to_string(),
      count,
    })
    .collect();
  kinds.sort_by_key(|kind| std::cmp::Reverse(kind.count));
  MemoryTreeNode {
    id: part.start(),
    count: part.count(),
    first_date: first_date.to_string(),
    last_date: last_date.to_string(),
    kinds,
    summary: chat.nodes().node_text(part).map(str::to_string),
  }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
