use std::collections::BTreeMap;

use anyhow::{anyhow, bail};
use eukhe_bend::rules::work_list::{outcome, Outcome};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::{SessionResult, Tx};
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::requests::{list_argument, trimmed};
use crate::durable::autonomous::read_doc;
use crate::durable::rlm::optional;
use crate::durable::{v1_doc, Checkpoint};

/// How a child accounts for one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ItemMark {
  Done,
  /// Not done, and why.
  Left {
    reason: String,
  },
}

/// A child's account of its items, by item id; a later account of an item
/// replaces the earlier one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemAccount {
  #[serde(default)]
  pub items: BTreeMap<String, ItemMark>,
}

pub(crate) static ITEMS_DOC: ConversationDoc<ItemAccount> =
  v1_doc("eukhe.rlm.items", LatestFork::Initial, Checkpoint::Default);

/// The account `conversation_id` keeps of its items; `None` when it gave
/// none.
///
/// # Errors
///
/// Read failures, or a document that does not decode.
pub async fn items_account(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<ItemAccount>> {
  read_doc(reader, &ITEMS_DOC, conversation_id, cx).await
}

/// Merge `marks` into the account of `conversation_id` inside a commit;
/// answers how many items the account holds after it.
pub(crate) async fn tx_account(
  tx: &Tx,
  conversation_id: ConversationId,
  marks: Vec<(String, ItemMark)>,
) -> SessionResult<usize> {
  let draft = tx.doc(&ITEMS_DOC, conversation_id).await?;
  let mut account: ItemAccount = from_json(&draft.value()?)?;
  account.items.extend(marks);
  draft.set("items", to_json(&account.items)?)?;
  Ok(account.items.len())
}

/// The marks of an `rlm.items` request: `done`, a list of item ids, and
/// `left`, each id with why; either may be absent. An empty id or reason,
/// or an id both done and left, is refused.
///
/// # Errors
///
/// A malformed `done` or `left`, an empty id or reason, an id in both.
pub(crate) fn marks(data: &Value) -> anyhow::Result<Vec<(String, ItemMark)>> {
  let id = |id: &str| {
    let Some(id) = Some(id.trim()).filter(|id| !id.is_empty()) else {
      return Err(anyhow!("rlm.items ids must be non-empty strings"));
    };
    Ok(id.to_owned())
  };
  let invalid_done = || anyhow!("rlm.items done must be a list of item ids");
  let done = list_argument(data.get("done"), invalid_done)?
    .iter()
    .map(|item| {
      let Some(item) = item.as_str() else {
        return Err(invalid_done());
      };
      Ok((id(item)?, ItemMark::Done))
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
  let left = optional(data.get("left"), Value::as_object, || {
    anyhow!("rlm.items left must map item ids to reasons")
  })?
  .into_iter()
  .flatten()
  .map(|(item, reason)| {
    let Some(reason) = trimmed(reason) else {
      return Err(::core::convert::Into::into(anyhow!(
        "rlm.items left needs a reason for {item}"
      )));
    };
    Ok((
      id(item)?,
      ItemMark::Left {
        reason: reason.to_owned(),
      },
    ))
  })
  .collect::<anyhow::Result<Vec<_>>>()?;
  if let Some((both, _)) = left
    .iter()
    .find(|(item, _)| done.iter().any(|(id, _)| id == item))
  {
    bail!("rlm.items names {both} both done and left");
  }
  Ok(done.into_iter().chain(left).collect())
}

/// Why an item is left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub(crate) enum LeftWhy {
  /// The child left it, with this reason.
  Left { reason: String },
  /// The child never accounted for it.
  Unaccounted,
}

/// One item a child handed back not done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LeftItem {
  pub(crate) id: String,
  pub(crate) why: LeftWhy,
}

/// A child that handed back with items left: how many its parent named,
/// and each one left, in its parent's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stopped {
  pub(crate) items: usize,
  pub(crate) left: Vec<LeftItem>,
}

/// The hand-back of a child's work list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HandBack {
  /// Every item is done (also: no items).
  Finished,
  Stopped(Stopped),
}

impl HandBack {
  /// The hand-back of the `items` its parent named, by the child's
  /// `account` (`None`: it gave none, so no item is done).
  pub(crate) fn of(items: &[String], account: Option<&ItemAccount>) -> Self {
    let mark = |id: &String| account.and_then(|account| account.items.get(id));
    let done: Vec<bool> = items
      .iter()
      .map(|id| matches!(mark(id), Some(ItemMark::Done)))
      .collect();
    match outcome(&done) {
      Outcome::Finished => Self::Finished,
      Outcome::Stopped { left } => Self::Stopped(Stopped {
        items: items.len(),
        left: left
          .into_iter()
          .filter_map(|at| items.get(at))
          .map(|id| LeftItem {
            id: id.clone(),
            why: match mark(id) {
              Some(ItemMark::Left { reason }) => LeftWhy::Left {
                reason: reason.clone(),
              },
              Some(ItemMark::Done) | None => LeftWhy::Unaccounted,
            },
          })
          .collect(),
      }),
    }
  }
}

impl Stopped {
  /// `stopped: <left> of <items> items left: <id> (<why>), ...`: the
  /// one-line form of the roster and `rlm.collect`.
  pub(crate) fn summary(&self) -> String {
    let left: Vec<String> = self.left.iter().map(LeftItem::line).collect();
    format!(
      "stopped: {} of {} items left: {}",
      self.left.len(),
      self.items,
      left.join(", ")
    )
  }

  /// The notice's body: the summary's count, then one item per line.
  pub(crate) fn text(&self) -> String {
    let lines: Vec<String> = self
      .left
      .iter()
      .map(|item| format!("- {}", item.line()))
      .collect();
    format!(
      "Stopped: {} of {} items left:\n{}",
      self.left.len(),
      self.items,
      lines.join("\n")
    )
  }
}

impl LeftItem {
  fn line(&self) -> String {
    match &self.why {
      LeftWhy::Left { reason } => format!("{} (left: {reason})", self.id),
      LeftWhy::Unaccounted => format!("{} (no account)", self.id),
    }
  }
}

/// The task text a child given `items` receives: `prompt`, then its items
/// and how it accounts for them.
pub(crate) fn task_text(prompt: &str, items: &[String]) -> String {
  if items.is_empty() {
    return prompt.to_owned();
  }
  format!(
        "{prompt}\n\nItems: {}.\nAccount for each before your hand-back: `await rlm.items(done=[...], left={{\"<id>\": \"<why>\"}})`; call it again as items change (the latest account of an item counts). An item not accounted done reaches your parent as left, and your hand-back as stopped.",
        items.join(", ")
    )
}

#[cfg(test)]
#[path = "work_list_tests.rs"]
mod tests;
