use std::path::Path;

use eukhe_bend::wire::{WireError, Writer, NAT_MAX};
use eukhe_bend::Entry;
use eukhe_types::daemon::{DaemonWorkerDescriptor, DaemonWorkerLifecycle};

/// Freshness tolerates only this much wall-clock skew between the
/// journal's writer and the boot reading it (two daemons on one shared
/// agent dir can disagree slightly). A timestamp further in the
/// future is not freshness proof: a clock rollback or a far-future
/// stamp must not zero the age — uncertainty never revives.
pub(crate) const REVIVAL_CLOCK_SKEW_MS: u64 = 60 * 1000;

/// One veto against relaunching a dead descriptor, with the park's log
/// reason (the reason lives in the daemon log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RevivalVeto {
  /// The supervisor already gave up on this worker (`lifecycle: failed`):
  /// the give-up verdict is durable — a later boot re-runs it, never the
  /// relaunch.
  GaveUp,
  /// The session's durable state is `archived`: the stop lifecycle's belt
  /// (#2592) is durable stop intent — no automatic path may flip it back
  /// active.
  SessionArchived,
  /// A live lease holds the session file: another worker process (this
  /// daemon's or another daemon's, on a shared agent dir) owns the
  /// session — one owning daemon, one owning worker.
  LiveLeaseHeld { pid: u32 },
  /// The newest `busy` record predates the freshness bound: the evidence
  /// of interrupted work is residue of an era that already ended, not a
  /// crash this boot must heal.
  StaleBusyEvidence { recorded_at: String },
  /// No `busy` record with a time stamp: nothing proves the interrupted
  /// work is fresh (the journal changed since the boot read it busy).
  NoBusyEvidence,
}

impl RevivalVeto {
  pub(crate) fn log_reason(&self) -> String {
    match self {
            RevivalVeto::GaveUp => {
                "was failed at the last give-up; not revived (reopens on the next client open)"
                    .to_string()
            }
            RevivalVeto::SessionArchived => {
                "its session is archived (stopped); not revived (reopens on the next client open)"
                    .to_string()
            }
            RevivalVeto::LiveLeaseHeld { pid } => format!(
                "a live worker (pid {pid}) holds its session lease; not revived (one owning daemon)"
            ),
            RevivalVeto::StaleBusyEvidence { recorded_at } => format!(
                "its busy evidence is stale (recorded {recorded_at}); not revived (reopens on the next client open)"
            ),
            RevivalVeto::NoBusyEvidence => {
                "no busy record proves fresh work; not revived (reopens on the next client open)"
                    .to_string()
            }
        }
  }
}

/// Whether a boot at `now_ms` may relaunch one dead descriptor.
/// `busy_recorded_at` is the newest `busy` record's timestamp when the
/// journal proves live work.
pub(crate) fn revival_veto(
  agent_dir: &Path,
  descriptor: &DaemonWorkerDescriptor,
  busy_recorded_at: Option<&str>,
  now_ms: u64,
) -> Option<RevivalVeto> {
  let session_file = descriptor.session_file.as_deref().map(Path::new);
  let facts = Facts {
    failed: matches!(descriptor.lifecycle, DaemonWorkerLifecycle::Failed),
    archived: session_file.is_some_and(session_is_archived),
    lease: session_file
      .and_then(|file| crate::lease::live_lease_owner(agent_dir, file))
      .map(|owner| owner.pid),
    // A stamp that does not parse, or one past the wire (beyond the
    // year 5138, so far past the clock and its skew), proves nothing.
    busy: if let Some(at) = busy_recorded_at {
      crate::util::iso_to_unix_ms(at)
        .filter(|ms| *ms <= NAT_MAX)
        .map_or(Busy::Unread, Busy::Stamp)
    } else {
      Busy::NoRecord
    },
    // The wall clock stays below the wire's bound until the year 5138.
    now_ms: now_ms.min(NAT_MAX),
  };
  eukhe_bend::expect_core(Entry::Revive, veto_call(&facts, busy_recorded_at))
}

/// What a boot found about one dead descriptor.
struct Facts {
  failed: bool,
  archived: bool,
  /// The pid of a live worker holding the session lease.
  lease: Option<u32>,
  busy: Busy,
  now_ms: u64,
}

/// The newest busy record.
enum Busy {
  /// No record with a stamp.
  NoRecord,
  /// A stamp that cannot be read.
  Unread,
  /// Recorded at this time (ms).
  Stamp(u64),
}

fn veto_call(
  facts: &Facts,
  busy_recorded_at: Option<&str>,
) -> Result<Option<RevivalVeto>, eukhe_bend::Error> {
  let mut request = Writer::new();
  request.bool(facts.failed).bool(facts.archived);
  request.optional(facts.lease.map(u64::from), Writer::nat);
  match facts.busy {
    Busy::NoRecord => request.tag(0),
    Busy::Unread => request.tag(1),
    Busy::Stamp(at) => request.tag(2).nat(at),
  };
  request
    .nat(facts.now_ms)
    .nat(crate::timeouts::derived().revival_busy_evidence_max_age_ms)
    .nat(REVIVAL_CLOCK_SKEW_MS);
  Entry::Revive.query(&mut request, |reader| {
    let veto = match reader.tag_of(6, "a revival veto")? {
      0 => None,
      1 => Some(RevivalVeto::GaveUp),
      2 => Some(RevivalVeto::SessionArchived),
      3 => Some(RevivalVeto::LiveLeaseHeld { pid: reader.u32()? }),
      4 => Some(RevivalVeto::NoBusyEvidence),
      // `tag_of` answers a tag below 6: this is 5.
      _ => {
        let Some(recorded_at) = busy_recorded_at else {
          return Err(::core::convert::Into::into(WireError::Malformed {
            at: 0,
            expected: "a stale veto only on a stamped busy record",
          }));
        };
        Some(RevivalVeto::StaleBusyEvidence {
          recorded_at: recorded_at.to_string(),
        })
      }
    };
    Ok(veto)
  })
}

/// The session file's durable state is the archived belt (#2592's stop
/// lifecycle): a state that cannot be read does not prove a stop, so it
/// does not veto (a missing or unreadable file leaves the belt unknown —
/// the create replay's own load decides there).
fn session_is_archived(session_file: &Path) -> bool {
  crate::session_store::read_session_info(session_file)
    .and_then(|info| info.state)
    .is_some_and(|state| state == "archived")
}

#[cfg(test)]
#[path = "revival_gate_tests.rs"]
mod tests;
