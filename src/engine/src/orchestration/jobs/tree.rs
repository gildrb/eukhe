use std::sync::{Arc, Weak};

use eukhe_bend::rules::once::{self, Mode, Policy, Record, Seen, Verdict};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::documents::{DocFamilyDefinition, SessionDocFamily};
use eukhe_durable::harness::define::section;
use eukhe_durable::harness::effects::{note_unknown, EffectKind, UnknownCause, UnknownEffect};
use eukhe_durable::harness::types::{InputSubmissionDraft, PromptInput, PromptSection, WhenBusy};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{CommitListener, SessionError, SessionResult};
use eukhe_durable::tree::{SessionTree, StateKind, StateNode};
use eukhe_durable::types::EntryId;
use eukhe_platform::kill_point::kill_point;
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::job::{CellStatus, JobId};
use eukhe_types::pi_ai::UserContent;
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::{JobEnd, JobKind, Wait};
use crate::execution::rlm::{now_millis, submit_notice, CustomNotice};
use crate::session::context::messages::JOB_SETTLED_CUSTOM_TYPE;
use crate::session::deps::SessionClosing;
use crate::session::{EukheSession, HostDeps, OpenedSession, ServiceStop, StoredWork};
use crate::storage::entries::input_entry;
use crate::storage::main_conversation::main_conversation_id;

pub const JOB_DOC_KIND: &str = "eukhe.job";

const BATCH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct JobDocState {
  kind: String,
  label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  exit: Option<i64>,
}

/// One `eukhe.job` document per job, keyed by the job id (version 1); the
/// seed is the value.
pub(super) static JOB_DOC: SessionDocFamily<JobDocState, JobDocState> = if let Ok(token) =
  SessionDocFamily::define(DocFamilyDefinition {
    kind: JOB_DOC_KIND,
    version: 1,
    initial: |seed| seed,
    migrate: None,
    checkpoint_when: None,
  }) {
  token
} else {
  panic!("eukhe.job has a valid version")
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct JobEnded {
  pub(super) id: JobId,
  pub(super) kind: JobKind,
  pub(super) label: String,
  pub(super) end: JobEnd,
}

pub const JOB_RECORD_FAILED_CUSTOM_TYPE: &str = "job_record_failed";

fn job_ids(tree: &SessionTree<StateNode>) -> Vec<String> {
  tree
    .iter()
    .filter(|(_, node)| {
      node.value.kind == StateKind::Document && node.value.value["kind"] == JOB_DOC_KIND
    })
    .filter_map(|(_, node)| node.value.value["key"].as_str().map(str::to_owned))
    .collect()
}

pub fn install(deps: &Arc<HostDeps>) {
  deps.add_service(Box::new(|opened: OpenedSession| {
    async move {
      let Some(queue) = opened.deps.jobs.take_queue() else {
        return Ok(None);
      };
      let table = Arc::downgrade(&opened.deps);
      let listener: CommitListener = Arc::new(move |publication, _| {
        if let Some(deps) = table.upgrade() {
          deps.jobs.observe(publication);
        }
      });
      let entries = opened.harness.subscribe_commits(listener)?;
      let writer = tokio::spawn(write_records(opened.harness.clone(), queue));
      let mode = match opened.stored_work {
        StoredWork::Resume => Mode::Resume,
        StoredWork::Stop => Mode::Stop,
      };
      let sweep = tokio::spawn(interrupt_stale(
        Arc::downgrade(&opened.deps),
        opened.harness.clone(),
        opened.main.clone(),
        mode,
      ));
      let stop: ServiceStop = Box::new(move || {
        async move {
          entries.unsubscribe();
          sweep.abort();
          writer.abort();
        }
        .boxed()
      });
      SessionResult::Ok(Some(stop))
    }
    .boxed()
  }));
}

#[tracing::instrument(skip_all, fields(job = %id))]
pub(super) async fn commit_start(
  harness: &Harness,
  id: &JobId,
  kind: JobKind,
  label: &str,
) -> SessionResult<()> {
  let id = id.clone();
  let seed = JobDocState {
    kind: kind.name().to_owned(),
    label: label.to_owned(),
    exit: None,
  };
  harness
    .commit(
      move |tx| async move {
        tx.doc_member(&JOB_DOC, id.as_str(), &seed).await?;
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await
}

#[tracing::instrument(skip_all)]
pub(super) async fn commit_exits(harness: &Harness, ends: &[JobEnded]) -> SessionResult<()> {
  let exits: Vec<(JobId, JobDocState, i64)> = ends
    .iter()
    .filter_map(|ended| match ended.end {
      JobEnd::Exited(code) => Some((
        ended.id.clone(),
        JobDocState {
          kind: ended.kind.name().to_owned(),
          label: ended.label.clone(),
          exit: None,
        },
        code,
      )),
      JobEnd::Killed => None,
    })
    .collect();
  if exits.is_empty() {
    return Ok(());
  }
  harness
    .commit(
      move |tx| async move {
        for (id, seed, code) in exits {
          let node = tx.doc_member(&JOB_DOC, id.as_str(), &seed).await?;
          node.set("exit", to_json(&code)?)?;
        }
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await?;
  kill_point("job", "exited");
  Ok(())
}

#[tracing::instrument(skip_all, fields(ends = ends.len()))]
async fn commit_ends(harness: &Harness, ends: Vec<JobEnded>) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        for JobEnded { id, end, .. } in ends {
          tracing::debug!(job = %id, ?end, "retiring the node of an ended job");
          tx.retire_doc(&JOB_DOC, id.as_str()).await?;
        }
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await
}

#[tracing::instrument(skip_all)]
pub(super) async fn write_records(harness: Harness, mut queue: mpsc::UnboundedReceiver<JobEnded>) {
  let mut batch = Vec::new();
  while queue.recv_many(&mut batch, BATCH).await > 0 {
    let ends = std::mem::take(&mut batch);
    if let Err(error) = commit_exits(&harness, &ends).await {
      tracing::warn!(%error, "recording the exits of a batch of jobs failed");
    }
    let Err(error) = commit_ends(&harness, ends.clone()).await else {
      kill_point("job", "finished");
      continue;
    };
    tracing::warn!(%error, "a batch of job ends failed; committing them one at a time");
    for ended in ends {
      let id = ended.id.clone();
      let Err(error) = commit_ends(&harness, vec![ended]).await else {
        kill_point("job", "finished");
        continue;
      };
      tracing::error!(job = %id, %error, "committing a job end failed");
      let notice = CustomNotice::new(
                JOB_RECORD_FAILED_CUSTOM_TYPE,
                format!(
                    "[job-record-failed]\n\nThe session could not record the end of the job {id}: {error}\nThe running-jobs section can be wrong about this job until the session opens again."
                ),
                true,
                None,
            );
      let delivered = async {
        let main = main_conversation_id(&harness, &BACKGROUND_CONTEXT).await?;
        submit_notice(&harness, main, &notice, &BACKGROUND_CONTEXT).await
      }
      .await;
      if let Err(error) = delivered {
        tracing::error!(job = %id, %error, "the notice of a failed job end failed");
      }
    }
  }
}

#[tracing::instrument(skip_all)]
async fn interrupt_stale(deps: Weak<HostDeps>, harness: Harness, main: Conversation, mode: Mode) {
  let Some(tree) = deps
    .upgrade()
    .and_then(|deps| deps.state_tree.get().and_then(Weak::upgrade))
  else {
    return;
  };
  let Some(held) = tree.read(|state| job_ids(state.tree())).await else {
    return;
  };
  drop(tree);
  let Some(deps) = deps.upgrade() else {
    return;
  };
  for id in held {
    let id = match JobId::new(id) {
      Ok(id) => id,
      Err(error) => {
        tracing::warn!(%error, "a job node with an invalid id");
        continue;
      }
    };
    if deps.jobs.recorded(&id) {
      continue;
    }
    if let Err(error) = settle_stale(&harness, &main, &deps.closing, &id, mode).await {
      tracing::error!(job = %id, %error, "settling a job of an earlier process failed");
    }
  }
}

#[tracing::instrument(skip_all, fields(job = %id))]
pub(super) async fn settle_stale(
  harness: &Harness,
  main: &Conversation,
  closing: &SessionClosing,
  id: &JobId,
  mode: Mode,
) -> SessionResult<()> {
  let cx = &BACKGROUND_CONTEXT;
  let Some(value) = harness.snapshot(&JOB_DOC, id.as_str(), cx).await? else {
    return Ok(());
  };
  let job: JobDocState = from_json(&JsonValue::Object(value)).map_err(SessionError::other)?;
  let seen = if job.exit.is_some() {
    Seen::Landed
  } else {
    Seen::Dark
  };
  let (_, verdict) = once::restart(
    [Record::Intended, Record::Started],
    mode,
    Policy::Never,
    seen,
  );
  let JobDocState { kind, label, exit } = job;
  let settled = match (verdict, exit) {
    (Verdict::Adopt, Some(code)) => Some(Stale::Ran { code }),
    (Verdict::Interrupt | Verdict::Launch, _) => Some(Stale::Interrupted),
    (Verdict::Adopt, None) => {
      return Err(SessionError::error(
        "The compiled core adopted a job whose exit is not on record",
      ))
    }
    (Verdict::Skip | Verdict::Abandon | Verdict::Settled, _) => None,
  };
  let effect = match settled {
    Some(stale) => {
      let draft = stale.notice(id, &kind, &label)?;
      let Some(admitted) = closing.admit(|| main.submit(draft, cx)).await else {
        return Ok(());
      };
      admitted.map(drop)?;
      stale.unknown(id, label, mode)
    }
    None => None,
  };
  let (conversation, id) = (main.id(), id.clone());
  harness
    .commit(
      move |tx| async move {
        tx.retire_doc(&JOB_DOC, id.as_str()).await?;
        if let Some(effect) = effect {
          note_unknown(&tx, conversation, &effect).await?;
        }
        Ok(())
      },
      cx,
    )
    .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stale {
  Ran { code: i64 },
  Interrupted,
}

impl Stale {
  fn notice(self, id: &JobId, kind: &str, label: &str) -> SessionResult<InputSubmissionDraft> {
    let (status, body, request_id) = match self {
            Self::Ran { code } => (
                if code == 0 {
                    CellStatus::Ok
                } else {
                    CellStatus::Error
                },
                format!(
                    "The background {kind} job {id} ({label:?}) ran to its end with exit code {code} before a crash or restart; its output is lost. It was not run again."
                ),
                format!("job-exited:{id}"),
            ),
            Self::Interrupted => (
                CellStatus::Interrupted,
                format!(
                    "The background {kind} job {id} ({label:?}) was cut by a crash or restart before its end was recorded: treated as not run. It may have partially run, and its output is lost. It was not run again; check the state it changes before you run it again."
                ),
                format!("job-interrupted:{id}"),
            ),
        };
    let report = Report::JobSettled {
      job: id.clone(),
      status,
    };
    let text = report.render(&body);
    let entry = input_entry(
      JOB_SETTLED_CUSTOM_TYPE,
      UserContent::Text(text.clone()),
      true,
      Some(serde_json::json!({
          "job": id.as_str(),
          "status": status.label(),
      })),
      InputOrigin::Report {
        report: report.clone(),
      },
    )
    .map_err(SessionError::other)?;
    Ok(InputSubmissionDraft {
      request_id: Some(request_id),
      content: UserContent::Text(text),
      when_busy: Some(WhenBusy::Steer),
      origin: InputOrigin::Report { report },
      entry: Some(entry),
    })
  }

  fn unknown(self, id: &JobId, label: String, mode: Mode) -> Option<UnknownEffect> {
    match self {
      Self::Ran { .. } => None,
      Self::Interrupted => {
        #[expect(
          clippy::cast_precision_loss,
          reason = "epoch milliseconds stay below 2^53"
        )]
        let at = now_millis() as f64;
        Some(UnknownEffect {
          id: format!("job:{id}"),
          kind: EffectKind::Job,
          what: label,
          at,
          cause: Some(match mode {
            Mode::Resume => UnknownCause::NotRepeatSafe,
            Mode::Stop => UnknownCause::RunStopped,
          }),
          settled_run: None,
          resolution: None,
        })
      }
    }
  }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Orphans {
  pub stopped: Vec<JobId>,
  pub stopping: Vec<JobId>,
}

#[tracing::instrument(skip_all)]
pub async fn stop_orphans(session: &EukheSession, target: Option<EntryId>) -> Orphans {
  let deps = session.deps();
  let killed = deps.jobs.rewind_to(target);
  let deadline = tokio::time::Instant::now() + deps.blocking_budget();
  let waits = killed
    .iter()
    .map(|job| super::wait_until(deadline, job.ended()));
  let mut orphans = Orphans::default();
  for (job, waited) in killed.iter().zip(futures::future::join_all(waits).await) {
    match waited {
      Wait::Settled(_) => orphans.stopped.push(job.id().clone()),
      Wait::Detached => orphans.stopping.push(job.id().clone()),
    }
  }
  if !killed.is_empty() {
    tracing::info!(?orphans, "a rewind stopped its orphan jobs");
  }
  orphans
}

pub fn running_jobs_section(deps: &Arc<HostDeps>) -> Arc<PromptSection> {
  let deps = Arc::downgrade(deps);
  section(
    "running-jobs",
    move |_input: &PromptInput, _cx| {
      let tree = deps
        .upgrade()
        .and_then(|deps| deps.state_tree.get().and_then(Weak::upgrade));
      async move {
        let Some(tree) = tree else {
          return Ok(None);
        };
        let ids = tree
          .read(|state| job_ids(state.tree()))
          .await
          .unwrap_or_default();
        let count = ids.len();
        let noun = if count == 1 { "job runs" } else { "jobs run" };
        Ok((count > 0).then(|| format!("{count} background {noun}: {}.", ids.join(", "))))
      }
      .boxed()
    },
    None,
  )
}
