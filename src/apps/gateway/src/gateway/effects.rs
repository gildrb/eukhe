use eukhe_client::saved_sessions::DaemonLauncher;
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::effects::{ledger_text, RanEffectsReply, UnknownEffect, UnknownEffectsReply};
use eukhe_types::undo::{diff_text, undo_text, DiffScope, TurnDiffReply, UndoReply};
use serde_json::Map;

use super::{typed_reply, Done, Gateway};
use crate::signal::Peer;

impl<L: DaemonLauncher> Gateway<L> {
  pub(super) async fn effects(&mut self, peer: &Peer) -> anyhow::Result<String> {
    let (client, binding) = self.routed_binding(peer).await?;
    let ran: RanEffectsReply = typed_reply(
      client,
      DaemonCommand::GetRanEffects {
        id: None,
        active_session_id: binding.active_session_id.clone(),
        rest: Map::default(),
      },
      "read the effects ledger",
      "read the get_ran_effects reply",
    )
    .await?;
    let unknown: UnknownEffectsReply = typed_reply(
      client,
      DaemonCommand::GetUnknownEffects {
        id: None,
        active_session_id: binding.active_session_id.clone(),
        rest: Map::default(),
      },
      "read the unknown effects",
      "read the get_unknown_effects reply",
    )
    .await?;
    Ok(
      std::iter::once(ledger_text(&ran.effects))
        .chain(unknown.effects.iter().map(UnknownEffect::line))
        .collect::<Vec<_>>()
        .join("\n"),
    )
  }

  pub(super) async fn undo(&mut self, peer: &Peer) -> anyhow::Result<String> {
    let (client, binding) = self.routed_binding(peer).await?;
    let reply: UndoReply = typed_reply(
      client,
      DaemonCommand::UndoTurn {
        id: None,
        active_session_id: binding.active_session_id.clone(),
        rest: Map::default(),
      },
      "undo",
      "read the undo_turn reply",
    )
    .await?;
    Ok(undo_text(&reply).trim_end().to_owned())
  }

  pub(super) async fn diff(&mut self, peer: &Peer, scope: DiffScope) -> anyhow::Result<Done> {
    let (client, binding) = self.routed_binding(peer).await?;
    let reply: TurnDiffReply = typed_reply(
      client,
      DaemonCommand::GetTurnDiff {
        id: None,
        active_session_id: binding.active_session_id.clone(),
        scope,
        rest: Map::default(),
      },
      "read the diff",
      "read the get_turn_diff reply",
    )
    .await?;
    let block = format!("```\n{}\n```", diff_text(&reply).trim_end());
    self.signal.send_markdown(peer, &block).await?;
    Ok(Done::Quiet)
  }
}
