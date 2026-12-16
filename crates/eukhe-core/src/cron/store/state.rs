//! State save/load for the cron job store: cross-process file locking
//! (an owned lockfile: a live holder is never taken over, and a release
//! removes only the releasing holder's own lock), state read/write helpers,
//! and the passes over a whole file (a claim pass, a recovery; the finish
//! step is in [`super::jobs`]). The compiled core decides each pass record
//! by record (`eukhe_bend::rules::cron`, `bend/cron_file.bend`): which jobs
//! a claim pass claims, which claim records stay, what each job becomes.
//! This file gathers the facts (a key per job id, whose each claim is) and
//! applies the answers. Section of the port of the `AgentCronJobStore`
//! half of core/cron-jobs.ts.
//!
//! Every change of a jobs file, a pass or a user's action alike, goes
//! through [`AgentCronJobStore::update_files`]: it reads the file under its
//! lock, decides on what it read, and writes under the same lock, so no
//! change is decided on a copy another process has since changed.
//!
//! A file that exists but cannot be read or parsed: the compiled core
//! decides (`rules::cron::moves_aside`) that an update moves it aside
//! (`<name>.corrupt-<ms>-<id>`) and starts from an empty state, and a read
//! leaves it and reads no jobs. Only a missing file reads as empty. A
//! record that does not parse is kept as its bytes: the passes answer
//! for the claim records too, and no pass changes a job record it cannot
//! read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eukhe_bend::rules::cron::{self as rule, Back, Hold, Reading, Slot, Took};
use serde_json::Value;
use uuid::Uuid;

use super::facts::{fact_of, next_text, next_text_at};
use super::owner::ClaimOwner;
use super::{
    iso_from_millis, now_millis, AgentCronDispatch, AgentCronDispatchRecord, AgentCronJob,
    AgentCronJobStore, CronJobsState,
};
use crate::cron::parse_iso_millis;
use crate::platform::lock_dir::LockDir;

const LOCK_STALE_MS: u64 = 30_000;

impl AgentCronJobStore {
    pub(crate) fn read_jobs(&self) -> Vec<AgentCronJob> {
        self.read_states()
            .into_iter()
            .flat_map(|state| state.jobs)
            .collect()
    }

    pub(crate) fn read_states(&self) -> Vec<CronJobsState> {
        self.files()
            .into_iter()
            .map(|(_, path)| read_jobs_state(&path))
            .collect()
    }

    /// The files of this store: the one file, or each registered session's
    /// artifact file with its session id.
    fn files(&self) -> Vec<(Option<String>, PathBuf)> {
        if self.file_path.is_none() {
            return self
                .session_artifact_files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|(session_id, path)| (Some(session_id.clone()), path.clone()))
                .collect();
        }
        vec![(None, self.require_file_path())]
    }

    /// The one way a jobs file changes: every file of the store is locked,
    /// read, handed to `change` (with each file's session id in artifact
    /// mode) and, when `change` succeeds, each file it changed is written
    /// while the locks are still held. A change that fails writes nothing.
    /// The heartbeat listeners hear of a change of the heartbeat catalog.
    ///
    /// # Errors
    ///
    /// Returns an error when a lock is not acquired (another process holds
    /// it), when a file cannot be read or written, or `change`'s error.
    fn update_files<T>(
        &self,
        change: impl FnOnce(&[Option<String>], &mut [CronJobsState]) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let (sessions, paths): (Vec<Option<String>>, Vec<PathBuf>) =
            self.files().into_iter().unzip();
        let guards = lock_states(&paths)?;
        let mut states = paths
            .iter()
            .map(|path| load_jobs_state(path))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let before: Vec<String> = states
            .iter()
            .map(|state| serde_json::to_string(state).unwrap_or_default())
            .collect();
        let heartbeats_before = Self::heartbeat_catalog_signature(&states);
        let result = change(&sessions, &mut states)?;
        let mut changed = false;
        for ((path, state), before) in paths.iter().zip(&states).zip(&before) {
            if serde_json::to_string(state).unwrap_or_default() != *before {
                guards.iter().try_for_each(LockDir::ensure_owned)?;
                write_jobs_state(path, state)?;
                changed = true;
            }
        }
        drop(guards);
        if changed {
            self.notify_job_change();
            if Self::heartbeat_catalog_signature(&states) != heartbeats_before {
                self.notify_heartbeat_change();
            }
        }
        Ok(result)
    }

    /// A pass over each file on its own (a claim pass, a recovery, a finish
    /// step): `mutator` changes one file's state and answers its
    /// dispatches.
    ///
    /// # Errors
    ///
    /// See [`Self::update_files`].
    pub(crate) fn mutate_states(
        &self,
        mut mutator: impl FnMut(&mut CronJobsState) -> Vec<AgentCronDispatch>,
    ) -> anyhow::Result<Vec<AgentCronDispatch>> {
        self.update_files(|_, states| Ok(states.iter_mut().flat_map(&mut mutator).collect()))
    }

    /// A user's action on the jobs: `change` sees every job of the store,
    /// in file order, as the files hold them now, and changes them in
    /// place (a new job is pushed). In artifact mode each job then goes to
    /// its session's file and each claim record follows its job (a claim
    /// record of no job stays in its file); a job of a session with no
    /// registered file is an error and nothing is written. The claim
    /// records and the records this build cannot read are never changed.
    ///
    /// # Errors
    ///
    /// See [`Self::update_files`]; also a job whose session has no
    /// registered artifact file.
    pub(crate) fn mutate_jobs<T>(
        &self,
        change: impl FnOnce(&mut Vec<AgentCronJob>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.update_files(|sessions, states| {
            if self.file_path.is_some() {
                return change(&mut states[0].jobs);
            }
            let mut jobs: Vec<AgentCronJob> = states
                .iter_mut()
                .flat_map(|state| std::mem::take(&mut state.jobs))
                .collect();
            let result = change(&mut jobs)?;
            partition_by_session(sessions, states, jobs)?;
            Ok(result)
        })
    }

    pub(crate) fn require_file_path(&self) -> PathBuf {
        self.file_path
            .clone()
            .expect("Cron job store requires a file path")
    }
}

/// Artifact mode: each job goes to the file of its session (in their
/// order), and each claim record to the file of its job's session; a claim
/// record of no job stays in its file.
///
/// # Errors
///
/// Returns an error when a job's session has no registered file.
fn partition_by_session(
    sessions: &[Option<String>],
    states: &mut [CronJobsState],
    jobs: Vec<AgentCronJob>,
) -> anyhow::Result<()> {
    let file_of = |session_id: &str| {
        sessions
            .iter()
            .position(|session| session.as_deref() == Some(session_id))
    };
    let mut job_file: HashMap<String, usize> = HashMap::new();
    for job in &jobs {
        let Some(file) = file_of(&job.session_id) else {
            anyhow::bail!(
                "cron job session artifact not registered: {}",
                job.session_id
            );
        };
        job_file.insert(job.id.clone(), file);
    }
    for job in jobs {
        let file = job_file[&job.id];
        states[file].jobs.push(job);
    }
    let mut moved: Vec<Vec<AgentCronDispatchRecord>> = vec![Vec::new(); states.len()];
    for (from, state) in states.iter_mut().enumerate() {
        for dispatch in std::mem::take(&mut state.dispatches) {
            let to = job_file.get(&dispatch.job_id).copied().unwrap_or(from);
            moved[to].push(dispatch);
        }
    }
    for (state, dispatches) in states.iter_mut().zip(moved) {
        state.dispatches = dispatches;
    }
    Ok(())
}

pub(crate) fn resolve_path(path: &str) -> String {
    Path::new("/")
        .join(eukhe_docs::lexical_normalize(Path::new(path)))
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn normalize_optional_label(label: Option<&str>) -> Option<String> {
    let trimmed = label.map(str::trim).filter(|label| !label.is_empty());
    trimmed.map(std::string::ToString::to_string)
}

/// The heartbeat a session runs: its newest active or paused heartbeat.
pub(crate) fn heartbeat_of<'a>(
    jobs: &'a [AgentCronJob],
    active_session_id: &str,
) -> Option<(usize, &'a AgentCronJob)> {
    jobs.iter()
        .enumerate()
        .filter(|(_, job)| job.is_session_heartbeat(active_session_id) && job.is_live())
        .max_by_key(|(_, job)| parse_iso_millis(&job.updated_at).unwrap_or(0))
}

impl CronJobsState {
    /// Every file pass uses the first position of a job id as its key.
    /// Claims name that same key, or none for an absent job. Passes that
    /// return a keep mask include unread claims after the readable ones.
    pub(super) fn project<T>(
        &self,
        claim: impl Fn(Option<u64>, &AgentCronDispatchRecord) -> T,
        unread: impl Iterator<Item = T>,
    ) -> (Vec<Slot>, Vec<T>) {
        let mut keys = HashMap::with_capacity(self.jobs.len());
        let slots = (0u64..)
            .zip(&self.jobs)
            .map(|(index, job)| Slot {
                key: *keys.entry(job.id.as_str()).or_insert(index),
                fact: fact_of(job),
            })
            .collect();
        let claims = self
            .dispatches
            .iter()
            .map(|record| claim(keys.get(record.job_id.as_str()).copied(), record))
            .chain(unread)
            .collect();
        (slots, claims)
    }

    /// Consume the core's keep mask in the same order as the projection.
    pub(super) fn apply_keep(
        &mut self,
        keep: Vec<bool>,
        cleared: impl FnMut(AgentCronDispatchRecord),
    ) {
        let mut keep = keep.into_iter();
        self.dispatches
            .extract_if(.., |_| !keep.next().unwrap_or(true))
            .for_each(cleared);
        self.unread_dispatches
            .retain(|_| keep.next().unwrap_or(true));
    }
}

/// A claim pass (the compiled core decides it: `rule::take_all`): each job
/// becomes what the core answers; a job it claims gets one claim record,
/// naming `owner` and counting as a live run of it.
pub(crate) fn claim_due_in_state(
    state: &mut CronJobsState,
    due_at: u64,
    claimed_at: u64,
    owner: &ClaimOwner,
) -> Vec<AgentCronDispatch> {
    let claimed_iso = iso_from_millis(claimed_at);
    let answers = {
        let (slots, claims) = state.project(|key, _| key, std::iter::empty());
        rule::take_all(&slots, &claims, due_at, claimed_at)
    };
    let mut dispatches = Vec::new();
    for (job, took) in state.jobs.iter_mut().zip(answers) {
        let (next, claim) = match took {
            Took::Keep => continue,
            Took::Roll(next) => (next, false),
            Took::Claim(next) => (next, true),
        };
        let next_run_at = next_text(job, next, claimed_at).ok().flatten();
        let scheduled_for = std::mem::replace(&mut job.next_run_at, next_run_at);
        job.updated_at.clone_from(&claimed_iso);
        if !claim {
            job.last_skipped_at = Some(claimed_iso.clone());
            continue;
        }
        let dispatch = AgentCronDispatchRecord {
            id: Uuid::new_v4().to_string(),
            job_id: job.id.clone(),
            claimed_at: claimed_iso.clone(),
            scheduled_for: scheduled_for.unwrap_or_default(),
            owner: owner.identity().clone(),
        };
        owner.start_running(&dispatch.id);
        dispatches.push(AgentCronDispatch {
            id: dispatch.id.clone(),
            job: job.clone(),
        });
        state.dispatches.push(dispatch);
    }
    dispatches
}

/// A recovery (the compiled core decides it: `rule::recover_all`, from
/// whose each claim record is): the claim records it clears go (this
/// process's own with no live run, a dead owner's); an active job whose
/// claim was cleared records the interruption. A one-shot is fired again
/// (`Back::Refire`): it stays active, due again at the occurrence of its
/// cleared claim record (`scheduledFor`), its run count kept, so the next
/// claim pass fires it under its original request id and a session that
/// already admitted the first fire dedupes this one onto it.
pub(crate) fn recover_interrupted_in_state(
    state: &mut CronJobsState,
    now: u64,
    recovered: &mut Vec<AgentCronJob>,
    owner: &ClaimOwner,
) {
    let swept = {
        let (slots, claims) = state.project(
            |key, dispatch| Hold::Held {
                key,
                who: owner.who(&dispatch.owner, &dispatch.id),
            },
            state.unread_dispatches.iter().map(|_| Hold::Unheld),
        );
        rule::recover_all(&slots, &claims)
    };
    let mut cleared = Vec::new();
    state.apply_keep(swept.keep, |dispatch| cleared.push(dispatch));
    for (job, back) in state.jobs.iter_mut().zip(swept.jobs) {
        match back {
            Back::Kept => continue,
            Back::Interrupted { status, next } => {
                job.status = status;
                job.next_run_at = next_text_at(job, next);
            }
            Back::Refire => {
                job.status = crate::cron::JobStatus::Active;
                job.next_run_at = cleared
                    .iter()
                    .find(|dispatch| dispatch.job_id == job.id)
                    .map(|dispatch| dispatch.scheduled_for.clone());
            }
        }
        job.last_error = Some("Interrupted before scheduled operation completion".to_string());
        job.updated_at = iso_from_millis(now);
        recovered.push(job.clone());
    }
}

/// Cross-process state locks, taken in path order: owned locks (the
/// `owner` file names this process and this hold), so a lock past the
/// staleness age is taken over only when its owner is provably dead, and
/// a release never removes another holder's lock. 100 attempts x 10ms, as
/// TS `withCronJobsStateLocks`.
///
/// # Errors
///
/// Returns an error when a lock stays held (contention) or cannot be made.
fn lock_states(paths: &[PathBuf]) -> anyhow::Result<Vec<LockDir>> {
    let mut unique: Vec<&PathBuf> = paths.iter().collect();
    unique.sort();
    unique.dedup();
    let mut guards = Vec::with_capacity(unique.len());
    for path in unique {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match LockDir::acquire_owned_retrying(
            path,
            std::time::Duration::from_millis(LOCK_STALE_MS),
            100,
            std::time::Duration::from_millis(10),
        ) {
            Ok(guard) => guards.push(guard),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    path = %path.display(),
                    "cron jobs state lock not acquired; skipped"
                );
                anyhow::bail!("cron jobs state lock not acquired; skipped");
            }
        }
    }
    Ok(guards)
}

/// The records of one list of the file: `None` when the value is not a list.
fn record_list(value: Option<Value>) -> Option<Vec<Value>> {
    match value {
        None => Some(Vec::new()),
        Some(Value::Array(records)) => Some(records),
        Some(
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_),
        ) => None,
    }
}

/// Split records into those this build reads and those it keeps as they are.
fn split_records<T: serde::de::DeserializeOwned>(records: Vec<Value>) -> (Vec<T>, Vec<Value>) {
    let mut read = Vec::new();
    let mut unread = Vec::new();
    for record in records {
        match T::deserialize(&record) {
            Ok(parsed) => read.push(parsed),
            Err(_) => unread.push(record),
        }
    }
    (read, unread)
}

fn read_state_file(path: &Path, reading: Reading) -> anyhow::Result<CronJobsState> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CronJobsState::default())
        }
        Err(error) => return open_corrupt(path, &format!("cannot be read: {error}"), reading),
    };
    let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(&raw) else {
        return open_corrupt(path, "is not a JSON object", reading);
    };
    let (Some(jobs), Some(dispatches)) = (
        record_list(object.shift_remove("jobs")),
        record_list(object.shift_remove("dispatches")),
    ) else {
        return open_corrupt(path, "has jobs or dispatches that are not a list", reading);
    };
    let (jobs, unread_jobs) = split_records(jobs);
    let (dispatches, unread_dispatches) = split_records(dispatches);
    Ok(CronJobsState {
        jobs,
        dispatches,
        unread_jobs,
        unread_dispatches,
        other_keys: object,
    })
}

/// A corrupt jobs file read for `reading`: the compiled core decides
/// whether it is moved aside (an update) or left in place (a read); either
/// way the file reads as no jobs.
///
/// # Errors
///
/// Returns an error when the file cannot be moved aside.
fn open_corrupt(path: &Path, reason: &str, reading: Reading) -> anyhow::Result<CronJobsState> {
    if !rule::moves_aside(reading) {
        tracing::warn!(path = %path.display(), %reason, "cron jobs file is corrupt; read as no jobs");
        return Ok(CronJobsState::default());
    }
    let name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    let aside = path.with_file_name(format!(
        "{name}.corrupt-{}-{}",
        now_millis(),
        Uuid::new_v4().simple()
    ));
    std::fs::rename(path, &aside).map_err(|error| {
        anyhow::anyhow!(
            "cron jobs file {} {reason} and cannot be moved aside: {error}",
            path.display()
        )
    })?;
    tracing::warn!(
        path = %path.display(),
        aside = %aside.display(),
        %reason,
        "cron jobs file is corrupt; moved aside"
    );
    Ok(CronJobsState::default())
}

/// Read a jobs file without changing it. A corrupt file reads as no jobs
/// and is reported.
pub(crate) fn read_jobs_state(path: &Path) -> CronJobsState {
    read_state_file(path, Reading::Read).unwrap_or_else(|error| {
        tracing::warn!(%error, "cron jobs file is corrupt; read as no jobs");
        CronJobsState::default()
    })
}

/// Read a jobs file for an update, under its lock. A corrupt file is
/// handled as the compiled core decides for an update (moved aside, the
/// update starting from an empty state).
///
/// # Errors
///
/// Returns an error when a corrupt file cannot be moved aside.
pub(crate) fn load_jobs_state(path: &Path) -> anyhow::Result<CronJobsState> {
    let state = read_state_file(path, Reading::Update)?;
    let unread = state.unread_jobs.len() + state.unread_dispatches.len();
    if unread > 0 {
        tracing::warn!(
            path = %path.display(),
            unread,
            "cron jobs file holds records this build cannot read; they are kept unchanged"
        );
    }
    Ok(state)
}

pub(crate) fn write_jobs_state(path: &Path, state: &CronJobsState) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut serialized = serde_json::to_string_pretty(state)?;
    serialized.push('\n');
    // The cron state opts into the shared durable write: TS
    // `writeJobsState` passes `{ mode: 0o600, fsync: true }`. Losing the
    // atomic rename after a power failure rolls back to the previous valid
    // file, which cron recovery already tolerates.
    crate::settings::storage::atomic_write_with(
        path,
        &serialized,
        crate::settings::storage::AtomicWriteOptions { fsync: true },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_ids_share_the_first_slot_but_keep_their_own_schedule() -> anyhow::Result<()> {
        use crate::cron::{store::input, JobSource};

        let job =
            input("poll", "every 1m", 1_700_000_000_000).heartbeat(JobSource::Heartbeat, "poll")?;
        let mut duplicate = job.clone();
        duplicate.next_run_at = None;
        let state = CronJobsState {
            jobs: vec![job, duplicate],
            ..Default::default()
        };
        let (slots, _) = state.project(|key, _| key, std::iter::empty());
        assert_eq!(
            slots
                .iter()
                .map(|slot| (slot.key, slot.fact.next))
                .collect::<Vec<_>>(),
            [(0, Some(1_700_000_060_000)), (0, None)]
        );
        Ok(())
    }

    #[test]
    fn jobs_state_write_propagates_physical_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.json");
        std::fs::create_dir(&path).unwrap();
        assert!(write_jobs_state(&path, &CronJobsState::default()).is_err());
    }

    /// Per-call-site served-path oracle (cron-jobs.ts:1697 passes
    /// `{ mode: 0o600, fsync: true }` — the TS test pins
    /// `expect(options).toMatchObject({ fsync: true, mode: 0o600 })`):
    /// the cron state write opts in and syncs exactly once, landing exactly
    /// `to_string_pretty(state) + "\n"` bytes.
    #[test]
    fn jobs_state_write_keeps_exactly_one_fsync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.json");
        let state = CronJobsState::default();
        let expected = format!("{}\n", serde_json::to_string_pretty(&state).unwrap());
        let before = crate::settings::storage::opt_in_fsync_calls();
        write_jobs_state(&path, &state).unwrap();
        assert_eq!(
            crate::settings::storage::opt_in_fsync_calls(),
            before + 1,
            "the cron state write must keep its one opt-in fsync"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(
            crate::platform::perms::file_mode(&path),
            Some(0o600),
            "the durable write keeps the private mode"
        );
    }
}
