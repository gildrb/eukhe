//! Path interning between the tracker and a boundary (`encoder`/`decoder` of
//! `delta/index.ts`).
//!
//! One pair per independent state stream: every decoder must observe exactly
//! the batches encoded by its matching encoder, beginning with that state's
//! base. An `r` resets both dictionaries.

use std::collections::HashMap;

use super::ops::{
    assert_move, assert_safe_path, DeltaError, Op, Path, PathError, Seg, UnresolvedPath, WireOp,
    WirePath,
};

/// Interns repeated paths of one ordered state stream.
///
/// ```
/// use eukhe_chord::delta::{decoder, encoder, Op, WireOp, WirePath};
/// let (mut enc, mut dec) = (encoder(), decoder());
/// let path = vec!["value".into()];
/// let wire = enc.encode(&[Op::Set(path.clone(), 1.into()), Op::Set(path.clone(), 2.into())]);
/// assert_eq!(wire[1], WireOp::Set(WirePath::Previous, 2.into()));
/// assert_eq!(dec.decode(&wire).unwrap()[1], Op::Set(path, 2.into()));
/// ```
#[derive(Debug, Default)]
pub struct Encoder {
    paths: HashMap<Path, Option<u64>>,
    next_id: u64,
}

/// A fresh [`Encoder`] (`encoder()`).
#[must_use]
pub fn encoder() -> Encoder {
    Encoder::default()
}

impl Encoder {
    /// Intern a path on its second use, defining its id before its first id
    /// reference.
    fn intern(&mut self, path: &[Seg], out: &mut Vec<WireOp>) -> WirePath {
        match self.paths.get_mut(path) {
            Some(Some(id)) => WirePath::Id(*id),
            Some(slot @ None) => {
                let id = self.next_id;
                *slot = Some(id);
                self.next_id += 1;
                out.push(WireOp::Define(id, path.to_vec()));
                WirePath::Id(id)
            }
            None => {
                self.paths.insert(path.to_vec(), None);
                WirePath::Inline(path.to_vec())
            }
        }
    }

    /// Encode one batch. Interns a path on its second use (`["#", id, path]`
    /// then the id) and omits the path of an op repeating the previous op's
    /// path within the batch.
    pub fn encode<'a>(&mut self, ops: &'a [Op]) -> Vec<WireOp> {
        // Only the dictionary survives a batch boundary.
        let mut previous = None;
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            let mut reference = |path: &'a [Seg]| {
                if previous.replace(path) == Some(path) {
                    WirePath::Previous
                } else {
                    self.intern(path, &mut out)
                }
            };
            let encoded = match op {
                Op::Replace(value) => {
                    // A base batch is a recovery point: what follows must be
                    // self-contained.
                    self.paths.clear();
                    self.next_id = 0;
                    previous = None;
                    WireOp::Replace(value.clone())
                }
                Op::Set(path, value) => WireOp::Set(reference(path), value.clone()),
                Op::Delete(path) => WireOp::Delete(reference(path)),
                Op::Append(path, text) => WireOp::Append(reference(path), text.clone()),
                Op::Truncate(path, count) => WireOp::Truncate(reference(path), *count),
                Op::Splice(path, index, remove, items) => {
                    WireOp::Splice(reference(path), *index, *remove, items.clone())
                }
                Op::Move(path, permutation) => WireOp::Move(reference(path), permutation.clone()),
            };
            out.push(encoded);
        }
        out
    }
}

/// Restores [`Op`]s from the [`WireOp`]s of one stream.
#[derive(Debug, Default)]
pub struct Decoder {
    paths: HashMap<u64, Path>,
}

/// A fresh [`Decoder`] (`decoder()`).
#[must_use]
pub fn decoder() -> Decoder {
    Decoder::default()
}

impl Decoder {
    /// Validate and decode one batch. After an error, discard the decoder and
    /// recover from a later `r`.
    ///
    /// # Errors
    ///
    /// An unsafe path, an undefined path id, or a short form without a previous path.
    pub fn decode(&mut self, wire: &[WireOp]) -> Result<Vec<Op>, DeltaError> {
        // Definitions emit nothing. The last output keeps its resolved path
        // even if a later definition rebinds the same id.
        let mut out: Vec<Op> = Vec::with_capacity(wire.len());
        for op in wire {
            let resolve = |reference: &WirePath| -> Result<Path, DeltaError> {
                // Inline safety precedes permutation validation; unresolved IDs follow it.
                if let WirePath::Inline(path) = reference {
                    assert_safe_path(path)?;
                }
                if let WireOp::Move(_, permutation) = op {
                    assert_move(permutation)?;
                }
                let path = match reference {
                    WirePath::Previous => out
                        .last()
                        .filter(|op| !op.is_replace())
                        .ok_or_else(|| PathError::path(&[]))?
                        .path(),
                    WirePath::Id(id) => self.paths.get(id).ok_or(PathError {
                        path: UnresolvedPath::Id(*id),
                    })?,
                    WirePath::Inline(path) => path.as_slice(),
                };
                Ok(path.to_vec())
            };
            let leaf = |reference| {
                let path = resolve(reference)?;
                if path.is_empty() {
                    return Err(DeltaError::from(PathError::path(&path)));
                }
                Ok(path)
            };
            let decoded = match op {
                WireOp::Define(id, path) => {
                    assert_safe_path(path)?;
                    self.paths.insert(*id, path.clone());
                    continue;
                }
                WireOp::Replace(value) => {
                    let base = Op::Replace(value.clone());
                    self.paths.clear();
                    base
                }
                WireOp::Set(reference, value) => Op::Set(leaf(reference)?, value.clone()),
                WireOp::Delete(reference) => Op::Delete(leaf(reference)?),
                WireOp::Append(reference, text) => Op::Append(leaf(reference)?, text.clone()),
                WireOp::Truncate(reference, count) => Op::Truncate(leaf(reference)?, *count),
                WireOp::Splice(reference, index, remove, items) => {
                    Op::Splice(resolve(reference)?, *index, *remove, items.clone())
                }
                WireOp::Move(reference, permutation) => {
                    Op::Move(resolve(reference)?, permutation.clone())
                }
            };
            out.push(decoded);
        }
        Ok(out)
    }
}
