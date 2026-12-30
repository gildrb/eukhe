use crate::errors::StorageError;
use crate::types::{DurableId, Seq, Storage};

#[must_use]
pub fn id_from_number<I: DurableId>(value: u64) -> I {
  I::from_number(value)
}

#[must_use]
pub fn seq_from_number(value: u64) -> Seq {
  Seq::from_number(value)
}

/// # Errors
pub async fn mint<I: DurableId, S: Storage + ?Sized>(storage: &S) -> Result<I, StorageError> {
  storage.mint_id().await.map(I::from_number)
}
