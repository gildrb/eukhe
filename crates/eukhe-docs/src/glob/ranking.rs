//! The ranking and the pages of one `glob`, decided by the compiled Bend
//! core (`bend/ffi_doc_glob.bend`, model `bend/doc_glob.bend`, laws
//! `laws/doc_glob.bend`): the core gets each matched path's time, asks for
//! the path itself only while it can still be on the page, keeps the best
//! `skip + page + 1` paths, and answers the page. Rust reads times, spells
//! paths and moves them; it keeps no path.

use std::num::NonZeroUsize;

use eukhe_bend::wire::{read_bool, read_nat, WireError, NAT_MAX};
use eukhe_bend::{Entry, Stepper};

use super::{GlobError, GlobMatch};

/// A glob's ranking in the core.
pub(super) struct Ranking {
    core: Stepper,
}

/// What the core answers for a page.
pub(super) struct Page {
    /// The page's paths, newest first, then by path.
    pub(super) matches: Vec<GlobMatch>,
    /// The `skip` of the next page, when paths follow this one.
    pub(super) next_skip: Option<u64>,
    /// The number of ranked paths, when the skip is at or past their end.
    pub(super) past_end: Option<u64>,
}

impl Ranking {
    /// A ranking for the page of `skip` and `limit` (none: the default
    /// page); numbers past the wire's range are cut to it.
    pub(super) fn open(skip: u64, limit: Option<NonZeroUsize>) -> Ranking {
        let (core, ()) = eukhe_bend::expect_core(
            Entry::DocGlob,
            Stepper::open_with(
                Entry::DocGlob,
                |request| {
                    request.nat(skip.min(NAT_MAX));
                    request.optional(limit, |writer, limit| {
                        writer.nat(u64::try_from(limit.get()).map_or(NAT_MAX, |n| n.min(NAT_MAX)))
                    });
                },
                |_| Ok(()),
            ),
        );
        Ranking { core }
    }

    /// Feeds the next matched path, changed at `modified_ms`; `spell`
    /// makes its display path only when the core can still keep it.
    ///
    /// # Errors
    ///
    /// The error of `spell`.
    pub(super) fn meet(
        &mut self,
        modified_ms: u64,
        spell: impl FnOnce() -> Result<String, GlobError>,
    ) -> Result<(), GlobError> {
        let modified_ms = modified_ms.min(NAT_MAX);
        let wanted = self.core.decide(
            |request| {
                request.tag(0).nat(modified_ms);
            },
            read_bool,
        );
        if !wanted {
            return Ok(());
        }
        let path = spell()?;
        self.core.decide(
            |request| {
                request.tag(1).nat(modified_ms).str(&path);
            },
            |_| Ok(()),
        );
        Ok(())
    }

    /// The page of the paths met so far. A directory's path ends in `/`.
    pub(super) fn page(mut self) -> Page {
        self.core.decide(
            |request| {
                request.tag(2);
            },
            |reader| {
                let next_skip = reader.optional(read_nat)?;
                let past_end = reader.optional(read_nat)?;
                let count = reader.count()?;
                let matches = (0..count)
                    .map(|_| {
                        let modified_ms = reader.nat()?;
                        let path = reader.str()?;
                        Ok(GlobMatch {
                            path: path.to_owned(),
                            modified_ms,
                            is_dir: path.ends_with('/'),
                        })
                    })
                    .collect::<Result<Vec<_>, WireError>>()?;
                Ok(Page {
                    matches,
                    next_skip,
                    past_end,
                })
            },
        )
    }
}
