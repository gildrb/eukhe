use serde::de::IgnoredAny;
use serde::Deserialize;

use super::Peer;

const MAX_IMAGES: usize = 4;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum ReceiveParams {
  Direct(Received),
  Subscribed { result: Received },
}

#[derive(Deserialize)]
pub(super) struct Received {
  envelope: Envelope,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
  source_number: Option<String>,
  source_uuid: Option<String>,
  data_message: Option<DataMessage>,
  sync_message: Option<SyncMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataMessage {
  timestamp: u64,
  message: Option<String>,
  #[serde(default)]
  attachments: Vec<Attachment>,
  group_info: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncMessage {
  sent_message: Option<SentMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentMessage {
  destination: Option<String>,
  destination_number: Option<String>,
  destination_uuid: Option<String>,
  #[serde(flatten)]
  data: DataMessage,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
  content_type: String,
  id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ImageRef {
  pub(super) id: String,
  pub(super) content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Draft {
  pub(super) peer: Peer,
  pub(super) sender: String,
  pub(super) timestamp: u64,
  pub(super) text: String,
  pub(super) images: Vec<ImageRef>,
}

fn same_id(id: Option<&str>, other: &str) -> bool {
  id.is_some_and(|id| id.eq_ignore_ascii_case(other))
}

pub(super) fn attachment_note(text: &mut String, content_type: &str, reason: &str) {
  if !text.is_empty() {
    text.push('\n');
  }
  text.push_str("[attachment ");
  text.push_str(content_type);
  text.push(' ');
  text.push_str(reason);
  text.push(']');
}

impl ReceiveParams {
  pub(super) fn into_draft(self, account: &str, allow: &[String]) -> Option<Draft> {
    let (ReceiveParams::Direct(Received { envelope })
    | ReceiveParams::Subscribed {
      result: Received { envelope },
    }) = self;
    let source_number = envelope.source_number.as_deref();
    let source_uuid = envelope.source_uuid.as_deref();
    let (peer, sender, data) = match (envelope.data_message, envelope.sync_message) {
      (Some(data), _) => {
        if data.group_info.is_some() {
          tracing::debug!("dropped a group message");
          return None;
        }
        let from = |id: &str| same_id(source_number, id) || same_id(source_uuid, id);
        if from(account) {
          tracing::debug!("dropped a message the account sent itself");
          return None;
        }
        let Some(entry) = allow.iter().find(|entry| from(entry)) else {
          tracing::warn!(
            sender = source_number.or(source_uuid).unwrap_or("unknown"),
            "dropped a message from a sender that is not allowed"
          );
          return None;
        };
        let sender = source_number.or(source_uuid).unwrap_or(entry).to_owned();
        (Peer::Contact(entry.clone()), sender, data)
      }
      (
        None,
        Some(SyncMessage {
          sent_message: Some(sent),
        }),
      ) => {
        let to_self = [
          sent.destination_number.as_deref(),
          sent.destination.as_deref(),
          sent.destination_uuid.as_deref(),
        ]
        .into_iter()
        .any(|destination| same_id(destination, account))
          || source_uuid.is_some_and(|own| same_id(sent.destination_uuid.as_deref(), own));
        if !to_self || sent.data.group_info.is_some() {
          tracing::debug!("dropped a sync message of a message to someone else");
          return None;
        }
        (Peer::NoteToSelf, account.to_owned(), sent.data)
      }
      (None, Some(SyncMessage { sent_message: None }) | None) => {
        tracing::debug!("dropped an envelope without a message");
        return None;
      }
    };
    let mut text = data.message.unwrap_or_default();
    if text.is_empty() && data.attachments.is_empty() {
      tracing::debug!("dropped a message without text or attachments");
      return None;
    }
    let mut images = Vec::new();
    for attachment in data.attachments {
      let reason = match (
        matches!(
          attachment.content_type.as_str(),
          "image/jpeg" | "image/png" | "image/webp" | "image/gif"
        ),
        attachment.id,
      ) {
        (true, Some(id)) if images.len() < MAX_IMAGES => {
          images.push(ImageRef {
            id,
            content_type: attachment.content_type,
          });
          continue;
        }
        (true, Some(_)) => &format!("skipped: at most {MAX_IMAGES} images per message"),
        (true, None) => "not downloaded",
        (false, Some(_) | None) => "not supported",
      };
      attachment_note(&mut text, &attachment.content_type, reason);
    }
    Some(Draft {
      peer,
      sender,
      timestamp: data.timestamp,
      text,
      images,
    })
  }
}
