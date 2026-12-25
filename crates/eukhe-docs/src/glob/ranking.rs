use std::num::NonZeroUsize;

use eukhe_bend::wire::{read_bool, read_nat, WireError, NAT_MAX};
use eukhe_bend::{Entry, Stepper};

use super::{GlobError, GlobMatch};

pub(super) struct Ranking {
  core: Stepper,
}

pub(super) struct Page {
  pub(super) matches: Vec<GlobMatch>,
  pub(super) next_skip: Option<u64>,
  pub(super) past_end: Option<u64>,
}

impl Ranking {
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

  /// # Errors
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
