//! Irreversible effects and per-prompt snapshots from the phone: the
//! end-of-run message (`run_report`, to the peer holding the floor, after
//! the run's answer), `/effects`, `/undo` and `/diff [all]`. The texts are
//! `eukhe_types`' (`run_report_text`, `ledger_text`, `undo_text`,
//! `diff_text`), the ones every surface shows.

use eukhe_client::saved_sessions::DaemonLauncher;
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::effects::{ledger_text, RanEffectsReply, UnknownEffect, UnknownEffectsReply};
use eukhe_types::undo::{diff_text, undo_text, DiffScope, TurnDiffReply, UndoReply};
use serde_json::Map;

use super::{typed_reply, Done, Gateway};
use crate::signal::Peer;

impl<L: DaemonLauncher> Gateway<L> {
    /// `/effects`: the session's ledger of irreversible effects that ran,
    /// then each step a crash left unknown.
    pub(super) async fn effects(&mut self) -> anyhow::Result<String> {
        let (client, binding) = self.routed_binding().await?;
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
        Ok(std::iter::once(ledger_text(&ran.effects))
            .chain(unknown.effects.iter().map(UnknownEffect::line))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// `/undo`: what it restored, and the irreversible effects of the
    /// undone prompt's run it could not take back.
    pub(super) async fn undo(&mut self) -> anyhow::Result<String> {
        let (client, binding) = self.routed_binding().await?;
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

    /// `/diff [all]`: the diff as a code block, in as many messages as it
    /// takes (sent here: nothing more to reply).
    pub(super) async fn diff(&mut self, peer: &Peer, scope: DiffScope) -> anyhow::Result<Done> {
        let (client, binding) = self.routed_binding().await?;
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
        self.send_markdown(peer, &block).await?;
        Ok(Done::Quiet)
    }
}
