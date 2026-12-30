use anyhow::Context;
use eukhe_client::daemon_client::DaemonClient;
use eukhe_client::saved_sessions::DaemonLauncher;
use eukhe_types::daemon::DaemonCommand;
use serde_json::{json, Map, Value};

use super::{recovery_exit, Binding, Conversation, Gateway, Opened, Peer};
use crate::sessions::{root_session, SavedSession, Selection, SessionRef, ROOT_SESSION_NAME};

impl<L: DaemonLauncher> Gateway<L> {
  pub(super) async fn arm_root(&mut self, schedule: &str) -> anyhow::Result<()> {
    let sessions = self.root_sessions().await?;
    let saved = root_session(&sessions);
    let opened = self.open(saved.map(SessionRef::from).as_ref()).await?;
    let binding = opened.binding;
    if saved.is_none() {
      self
        .link
        .client
        .request_ok(DaemonCommand::Rename {
          id: None,
          active_session_id: binding.active_session_id.clone(),
          name: ROOT_SESSION_NAME.to_string(),
          renamed_by: None,
          rest: Map::default(),
        })
        .await
        .context("name the root session")?;
    }
    self
      .link
      .client
      .request_ok(super::root_heartbeat(&binding.active_session_id, schedule))
      .await
      .with_context(|| {
        format!("set the root session's heartbeat (gateway.rootHeartbeat {schedule:?})")
      })?;
    tracing::info!(%schedule, session = %binding.session.path, "the root session's heartbeat runs");
    self.link.detach(&binding.active_session_id).await?;
    self.root = Some(binding.session);
    Ok(())
  }

  pub(super) async fn ensure_connection(&mut self) -> anyhow::Result<()> {
    if self.link.is_dead() {
      if recovery_exit(self.recover().await).is_some() {
        self.stop_requested = true;
        anyhow::bail!("the daemon runs another eukhe build; stopping the gateway");
      }
      anyhow::ensure!(!self.link.is_dead(), "the daemon is not reachable");
    }
    Ok(())
  }

  pub(super) async fn restore(&mut self, peer: &Peer) -> anyhow::Result<()> {
    self.ensure_connection().await?;
    if !self.chats.contains_key(peer) {
      let saved = Selection::for_peer(&self.config, peer).load().await?;
      if let Some(target) = saved.as_ref().or(self.root.as_ref()) {
        let opened = self.open(Some(target)).await?;
        self.chats.insert(peer.clone(), Conversation::new(opened));
      }
    }
    Ok(())
  }

  pub(super) async fn routed_binding(
    &mut self,
    peer: &Peer,
  ) -> anyhow::Result<(&DaemonClient, &Binding)> {
    self.restore(peer).await?;
    if !self.chats.contains_key(peer) {
      self.select(peer, None).await?;
    }
    let chat = self.chats.get(peer).context("no Signal session is open")?;
    Ok((&self.link.client, &chat.binding))
  }

  pub(super) async fn latest(&mut self, peer: &Peer) -> anyhow::Result<()> {
    self.ensure_connection().await?;
    if let Some(root) = &self.root {
      let opened = self.open(Some(root)).await?;
      self.install(peer, opened).await
    } else {
      let sessions = self.root_sessions().await?;
      self.select(peer, sessions.first()).await
    }
  }

  pub(super) async fn select(
    &mut self,
    peer: &Peer,
    saved: Option<&SavedSession>,
  ) -> anyhow::Result<()> {
    self.ensure_connection().await?;
    let target = saved.map(SessionRef::from);
    let opened = self.open(target.as_ref()).await?;
    self.install(peer, opened).await
  }

  async fn install(&mut self, peer: &Peer, opened: Opened) -> anyhow::Result<()> {
    if let Err(error) = Selection::for_peer(&self.config, peer)
      .save(&opened.binding.session)
      .await
    {
      self.detach_unused(&opened.binding.active_session_id).await;
      return Err(error);
    }
    if let Some(chat) = self.chats.get(peer) {
      if chat.binding.active_session_id == opened.binding.active_session_id {
        return Ok(());
      }
    }
    if let Some(mut old) = self.chats.insert(peer.clone(), Conversation::new(opened)) {
      old.stop_typing(&self.signal, peer).await;
      self.detach_unused(&old.binding.active_session_id).await;
    }
    Ok(())
  }

  async fn detach_unused(&self, active_session_id: &str) {
    if self.link.is_dead()
      || self
        .chats
        .values()
        .any(|chat| chat.binding.active_session_id == active_session_id)
    {
      return;
    }
    if let Err(error) = self.link.detach(active_session_id).await {
      tracing::warn!(error = %format!("{error:#}"), "detach from the previous session failed");
    }
  }

  #[tracing::instrument(skip_all)]
  async fn open(&self, target: Option<&SessionRef>) -> anyhow::Result<Opened> {
    let mut create_config = Value::Object(self.config.create_config.clone());
    create_config["sessionDir"] = json!(self.config.session_dir.display().to_string());
    if target.is_none() {
      create_config["cwd"] = json!(self.config.new_session_cwd);
    }
    self.link.open(target, create_config).await
  }

  pub(super) async fn reattach(&mut self, peer: &Peer) -> anyhow::Result<()> {
    let chat = self
      .chats
      .get_mut(peer)
      .context("no Signal session is open")?;
    let binding = &chat.binding;
    let opened = self
      .link
      .open(Some(&binding.session), binding.create_config.clone())
      .await?;
    chat.reattached(opened, &self.signal, peer).await;
    Ok(())
  }

  pub(super) async fn reconnect_chats(&mut self, previous: Option<&str>) {
    for peer in self.attached_peers(previous) {
      if let Err(error) = self.reattach(&peer).await {
        tracing::warn!(error = %format!("{error:#}"), "re-attach failed");
        if let Some(mut chat) = self.chats.remove(&peer) {
          chat
            .lost(&self.signal, &peer, &format!("lost the session: {error:#}"))
            .await;
        }
      }
    }
  }

  pub(super) fn attached_peers(&self, active: Option<&str>) -> Vec<Peer> {
    self
      .chats
      .iter()
      .filter(|(_, chat)| active.is_none_or(|id| chat.binding.active_session_id == id))
      .map(|(peer, _)| peer.clone())
      .collect()
  }
}
