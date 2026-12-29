mod envelope;
mod rpc;

use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::style::StyledText;
use crate::SignalConfig;
use envelope::ReceiveParams;
use rpc::{Notification, Rpc};

const INBOUND_QUEUE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Peer {
  NoteToSelf,
  Contact(String),
}

impl Peer {
  pub(crate) fn address<'a>(&'a self, note_to_self: &'a str) -> &'a str {
    match self {
      Self::NoteToSelf => note_to_self,
      Self::Contact(contact) => contact,
    }
  }
}

pub(crate) struct Inbound {
  pub(crate) peer: Peer,
  pub(crate) timestamp: u64,
  pub(crate) text: String,
  pub(crate) images: Vec<InboundImage>,
}

pub(crate) struct InboundImage {
  pub(crate) mime_type: String,
  pub(crate) data_base64: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typing {
  Started,
  Stopped,
}

#[derive(Clone)]
pub(crate) struct SignalCli {
  rpc: Rpc,
  account: Arc<str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendParams<'a> {
  #[serde(flatten)]
  to: Recipient<'a>,
  message: &'a str,
  #[serde(skip_serializing_if = "<[String]>::is_empty")]
  text_style: &'a [String],
}

#[derive(Serialize)]
#[serde(untagged)]
enum Recipient<'a> {
  Contact {
    recipient: [&'a str; 1],
  },
  #[serde(rename_all = "camelCase")]
  NoteToSelf {
    note_to_self: bool,
    notify_self: bool,
  },
}

#[derive(Deserialize)]
struct SendResult {
  timestamp: u64,
}

#[derive(Serialize)]
struct TypingParams<'a> {
  recipient: [&'a str; 1],
  stop: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptParams<'a> {
  recipient: &'a str,
  target_timestamp: [u64; 1],
  #[serde(rename = "type")]
  kind: &'static str,
}

#[derive(Serialize)]
struct AttachmentParams<'a> {
  id: &'a str,
  recipient: &'a str,
}

#[derive(Deserialize)]
struct AttachmentData {
  data: String,
}

impl SignalCli {
  /// # Errors
  #[tracing::instrument(skip_all, fields(account = %config.account))]
  pub(crate) async fn spawn(config: &SignalConfig) -> Result<(SignalCli, mpsc::Receiver<Inbound>)> {
    let (inbound, receiver) = mpsc::channel(INBOUND_QUEUE);
    let (notify, notifications) = mpsc::unbounded_channel();
    let rpc = Rpc::start(config.cli_path.clone(), config.account.clone(), notify).await?;
    let cli = SignalCli {
      rpc,
      account: Arc::from(config.account.as_str()),
    };
    tokio::spawn(deliver(
      cli.clone(),
      config.allow.clone(),
      notifications,
      inbound,
    ));
    Ok((cli, receiver))
  }

  /// # Errors
  #[tracing::instrument(skip(self, text))]
  pub(crate) async fn send(&self, peer: &Peer, text: &StyledText) -> Result<u64> {
    let to = match peer {
      Peer::NoteToSelf => Recipient::NoteToSelf {
        note_to_self: true,
        notify_self: true,
      },
      Peer::Contact(id) => Recipient::Contact { recipient: [id] },
    };
    let params = SendParams {
      to,
      message: &text.text,
      text_style: &text.styles,
    };
    let sent: SendResult = self.rpc.call("send", &params).await?;
    Ok(sent.timestamp)
  }

  /// # Errors
  #[tracing::instrument(skip(self))]
  pub(crate) async fn typing(&self, peer: &Peer, typing: Typing) -> Result<()> {
    let recipient = peer.address(&self.account);
    self
      .rpc
      .notify(
        "sendTyping",
        &TypingParams {
          recipient: [recipient],
          stop: typing == Typing::Stopped,
        },
      )
      .await
  }

  /// # Errors
  #[tracing::instrument(skip(self))]
  pub(crate) async fn read_receipt(&self, peer: &Peer, timestamp: u64) -> Result<()> {
    let Peer::Contact(id) = peer else {
      return Ok(());
    };
    self
      .rpc
      .notify(
        "sendReceipt",
        &ReceiptParams {
          recipient: id,
          target_timestamp: [timestamp],
          kind: "read",
        },
      )
      .await
  }
}

#[tracing::instrument(skip_all)]
async fn deliver(
  cli: SignalCli,
  allow: Vec<String>,
  mut notifications: mpsc::UnboundedReceiver<Notification>,
  inbound: mpsc::Sender<Inbound>,
) {
  while let Some(notification) = tokio::select! {
      () = inbound.closed() => return,
      notification = notifications.recv() => notification,
  } {
    if notification.method != "receive" {
      tracing::debug!(
        method = notification.method,
        "ignored a signal-cli notification"
      );
      continue;
    }
    let params = match serde_json::from_value::<ReceiveParams>(notification.params) {
      Ok(params) => params,
      Err(error) => {
        tracing::warn!(%error, "unrecognized signal-cli receive notification");
        continue;
      }
    };
    let Some(draft) = params.into_draft(&cli.account, &allow) else {
      continue;
    };
    let mut text = draft.text;
    let mut images = Vec::with_capacity(draft.images.len());
    for image in draft.images {
      let fetched: Result<AttachmentData> = cli
        .rpc
        .call(
          "getAttachment",
          &AttachmentParams {
            id: &image.id,
            recipient: &draft.sender,
          },
        )
        .await;
      match fetched {
        Ok(fetched) => images.push(InboundImage {
          mime_type: image.content_type,
          data_base64: fetched.data,
        }),
        Err(error) => {
          tracing::warn!("failed to fetch an image attachment: {error:#}");
          envelope::attachment_note(&mut text, &image.content_type, "could not be loaded");
        }
      }
    }
    let message = Inbound {
      peer: draft.peer,
      timestamp: draft.timestamp,
      text,
      images,
    };
    if inbound.send(message).await.is_err() {
      return;
    }
  }
}
