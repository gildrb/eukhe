mod apply;
mod codec;
mod diff;
mod draft;
mod ops;
mod overlap;
mod tracker;

pub use apply::{
  apply, apply_immutable, apply_immutable_batches, try_apply_immutable_batches, BatchError,
};
pub use codec::{decoder, encoder, Decoder, Encoder};
pub use diff::diff_revisions;
pub use draft::{Draft, DraftItem, Placement};
pub use ops::{
  assert_safe_json_path, assert_safe_path, assert_valid_op, assert_valid_wire_op,
  is_reserved_segment, path_json, DeltaError, Op, Path, PathError, Seg, UnresolvedPath,
  UnsafePathError, WireOp, WirePath, RESERVED_SEGMENTS,
};
pub use overlap::{overlap, overlap_with, DEFAULT_OVERLAP_CANDIDATES, DEFAULT_OVERLAP_PROBE};
pub use tracker::{track, Change, Prepared, Tracker, TrackerError};

/// The most operations one delta batch carries: a diff past it falls back to
/// a replacement, an emission past it stops folding.
pub(crate) const MAX_DELTA_OPERATIONS: usize = 4_096;

/// The UTF-16 window the delta producers scan for a shared string overlap.
pub(crate) const OVERLAP_SCAN: usize = 65_536;

/// Whether a batch begins with a replacement (`isBase`). Flush guarantees `r`
/// is first or absent, so this is exact.
#[must_use]
pub fn is_base(ops: &[Op]) -> bool {
  ops.first().is_some_and(Op::is_replace)
}
