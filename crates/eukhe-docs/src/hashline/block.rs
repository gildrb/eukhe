//! Block ops (`PUT N*:`, `PUT <N*:`, `PUT >N*:`, `CUT N*`, register forms).
//!
//! omp resolves `N*` to the syntactic block opening on line N with
//! tree-sitter. eukhe has no block resolver, so every block op is rejected
//! with omp's no-resolver message (`BLOCK_RESOLVER_UNAVAILABLE`) instead of
//! being guessed at.

use super::{messages::BLOCK_RESOLVER_UNAVAILABLE, types::Edit};
use crate::error::EditError;

pub(super) fn first_block(edits: &[Edit]) -> Option<u32> {
    edits.iter().find_map(|edit| match edit {
        Edit::Block { line_num, .. } => Some(*line_num),
        Edit::Insert { .. } | Edit::Delete { .. } | Edit::Cut { .. } | Edit::Paste { .. } => None,
    })
}

/// Reject an edit stream that contains a block locator.
pub(crate) fn reject_block_edits(edits: &[Edit]) -> Result<(), EditError> {
    if let Some(line_num) = first_block(edits) {
        return Err(EditError::apply(format!(
            "line {line_num}: {BLOCK_RESOLVER_UNAVAILABLE}"
        )));
    }
    Ok(())
}
