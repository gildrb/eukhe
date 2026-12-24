use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::transaction::LoadedDocument;
use crate::types::DocumentId;

const DEFAULT_DOCUMENT_RETENTION_MS: f64 = 600_000.0;

#[must_use]
pub fn document_retention(ms: Option<f64>) -> f64 {
  match ms {
    Some(ms) if ms >= 0.0 => ms,
    _ => DEFAULT_DOCUMENT_RETENTION_MS,
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentCacheSizes {
  pub cached: usize,
  pub idle: usize,
  pub attached: usize,
}

pub(super) struct PendingSweep {
  pub(super) at: f64,
  pub(super) id: u64,
  pub(super) timer: Option<tokio::task::JoinHandle<()>>,
}

struct IdleUse {
  address_id: String,
  since: f64,
}

#[derive(Default)]
pub(super) struct DocumentCache {
  documents: HashMap<String, Arc<LoadedDocument>>,
  idle: HashMap<String, u64>,
  idle_order: BTreeMap<u64, IdleUse>,
  next_order: u64,
  attached: HashMap<DocumentId, usize>,
  sweep: Option<PendingSweep>,
  next_sweep: u64,
}

impl DocumentCache {
  pub(super) fn get(&self, address_id: &str) -> Option<&Arc<LoadedDocument>> {
    self.documents.get(address_id)
  }

  pub(super) fn insert(&mut self, document: Arc<LoadedDocument>) {
    self.documents.insert(document.address_id.clone(), document);
  }

  pub(super) fn drop_document(&mut self, address_id: &str) {
    self.documents.remove(address_id);
    self.forget_idle(address_id);
  }

  pub(super) fn unload(&mut self) {
    self.documents.clear();
    self.idle.clear();
    self.idle_order.clear();
  }

  pub(super) fn close(&mut self) {
    self.unload();
    self.attached.clear();
  }

  pub(super) fn stop_sweep(&mut self) {
    if let Some(timer) = self.sweep.take().and_then(|sweep| sweep.timer) {
      timer.abort();
    }
  }

  pub(super) fn sizes(&self) -> DocumentCacheSizes {
    DocumentCacheSizes {
      cached: self.documents.len(),
      idle: self.idle.len(),
      attached: self.attached.len(),
    }
  }

  pub(super) fn idle_candidate(&self, address_id: &str) -> bool {
    self
      .documents
      .get(address_id)
      .is_some_and(|cached| !self.attached.contains_key(&cached.record.id))
  }

  pub(super) fn touch(&mut self, address_id: &str, now: f64, retention: f64) -> bool {
    let Some(cached) = self.documents.get(address_id) else {
      return false;
    };
    if self.attached.contains_key(&cached.record.id) {
      return false;
    }
    if let Some(previous) = self.idle.get(address_id) {
      let since = self.idle_order.get(previous).map(|idle| idle.since);
      if since.is_some_and(|since| now - since < f64::min(1_000.0, retention / 10.0)) {
        return false;
      }
      self.idle_order.remove(previous);
    }
    let order = self.next_order;
    self.next_order += 1;
    self.idle.insert(address_id.to_owned(), order);
    self.idle_order.insert(
      order,
      IdleUse {
        address_id: address_id.to_owned(),
        since: now,
      },
    );
    self
      .sweep
      .as_ref()
      .is_none_or(|sweep| sweep.at > now + retention)
  }

  pub(super) fn next_sweep_at(&self, retention: f64) -> Option<f64> {
    let at = self.idle_order.values().next()?.since + retention;
    if self.sweep.as_ref().is_some_and(|sweep| sweep.at <= at) {
      return None;
    }
    Some(at)
  }

  pub(super) fn next_sweep_id(&mut self) -> u64 {
    let id = self.next_sweep;
    self.next_sweep += 1;
    id
  }

  pub(super) fn replace_sweep(&mut self, sweep: PendingSweep) {
    self.stop_sweep();
    self.sweep = Some(sweep);
  }

  pub(super) fn finish_sweep(&mut self, id: u64) {
    if self.sweep.as_ref().is_some_and(|sweep| sweep.id == id) {
      self.sweep = None;
    }
  }

  pub(super) fn expire(&mut self, expired: f64) {
    while let Some(entry) = self.idle_order.first_entry() {
      if entry.get().since > expired {
        break;
      }
      let IdleUse { address_id, .. } = entry.remove();
      self.idle.remove(&address_id);
      self.documents.remove(&address_id);
    }
  }

  pub(super) fn pin(&mut self, address_id: &str, record_id: DocumentId) {
    *self.attached.entry(record_id).or_insert(0) += 1;
    self.forget_idle(address_id);
  }

  pub(super) fn unpin(&mut self, address_id: &str, record_id: DocumentId) -> bool {
    let Some(count) = self.attached.get_mut(&record_id) else {
      return false;
    };
    *count -= 1;
    if *count > 0 {
      return false;
    }
    self.attached.remove(&record_id);
    self
      .documents
      .get(address_id)
      .is_some_and(|cached| cached.record.id == record_id)
  }

  fn forget_idle(&mut self, address_id: &str) {
    if let Some(order) = self.idle.remove(address_id) {
      self.idle_order.remove(&order);
    }
  }
}
