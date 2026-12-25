use std::path::Path;
use std::sync::Arc;

use eukhe_bend::rules::kin::{admit, Admission, Edge, Message};

use crate::registry::ResidentWorker;
use crate::rlm_roster::session_family_key;
use crate::supervisor::Supervisor;

pub(crate) struct KinView {
  sender: String,
  edges: Vec<(String, String)>,
}

fn session_key(session_file: Option<&Path>, worker_id: &str) -> String {
  if let Some(file) = session_file {
    session_family_key(file).to_string_lossy().into_owned()
  } else {
    format!("worker:{worker_id}")
  }
}

impl KinView {
  /// # Errors
  pub(crate) fn admit(
    &self,
    target_file: Option<&Path>,
    target_worker: &str,
    target_label: &str,
  ) -> Result<(), String> {
    let target = session_key(target_file, target_worker);
    let edges: Vec<Edge<'_>> = self
      .edges
      .iter()
      .map(|(child, parent)| Edge { child, parent })
      .collect();
    match admit(&Message {
      sender: &self.sender,
      target: &target,
      edges: &edges,
    }) {
      Admission::Admit(_) => Ok(()),
      Admission::Refuse(reason) => Err(format!("Cannot message {target_label}: {reason}")),
    }
  }
}

impl Supervisor {
  /// # Errors
  pub(crate) async fn kin_view(
    self: &Arc<Self>,
    source: &ResidentWorker,
  ) -> anyhow::Result<KinView> {
    let session_file = source.descriptor.lock().await.session_file.clone();
    self
      .kin_view_of(session_file.as_deref().map(Path::new), &source.worker_id)
      .await
  }

  /// # Errors
  pub(crate) async fn kin_view_of(
    self: &Arc<Self>,
    session_file: Option<&Path>,
    session_id: &str,
  ) -> anyhow::Result<KinView> {
    let edges = self
      .rlm_spawn_ledger_for(None)
      .await?
      .live_edges()?
      .into_iter()
      .map(|edge| {
        (
          session_family_key(Path::new(&edge.child))
            .to_string_lossy()
            .into_owned(),
          session_family_key(Path::new(&edge.parent))
            .to_string_lossy()
            .into_owned(),
        )
      })
      .collect();
    Ok(KinView {
      sender: session_key(session_file, session_id),
      edges,
    })
  }

  /// # Errors
  pub(crate) async fn admit_kin_resident(
    self: &Arc<Self>,
    source: &ResidentWorker,
    target: &ResidentWorker,
    target_label: &str,
  ) -> Result<(), String> {
    let view = self
      .kin_view(source)
      .await
      .map_err(|error| format!("{error:#}"))?;
    let target_file = target.descriptor.lock().await.session_file.clone();
    view.admit(
      target_file.as_deref().map(Path::new),
      &target.worker_id,
      target_label,
    )
  }
}

#[cfg(test)]
#[path = "kin_gate_tests.rs"]
mod tests;
