use eukhe_durable::types::{
  CommitChange, CommitPublication, InputSubmission, Seq, SubmissionId, SubmissionRecord,
  SubmissionState, WriteSubmission, ROOT_CONVERSATION_ID,
};

use super::{cut_turn, ended_run, EndedRun, LoopDoc};

fn ended(request_ids: &[&str]) -> EndedRun {
  EndedRun {
    conversation_id: ROOT_CONVERSATION_ID,
    aborted: true,
    request_ids: request_ids.iter().map(|id| (*id).to_owned()).collect(),
  }
}

/// After a compaction sent iteration 2 again (one resend), the end of
/// its first send is the cut turn's; the end of the resend, of another
/// iteration or of the user's own input is not.
#[test]
fn a_cut_turn_is_known_by_an_earlier_request_id() {
  let mut doc = LoopDoc {
    loop_id: Some("a1".to_owned()),
    resends: 1,
    ..LoopDoc::default()
  };
  doc.state.iteration = 2;
  assert!(cut_turn(&doc, &ended(&["loop:a1:2"])));
  assert!(cut_turn(&doc, &ended(&["user", "loop:a1:2"])));
  assert!(!cut_turn(&doc, &ended(&["loop:a1:2:1"])));
  assert!(!cut_turn(&doc, &ended(&["loop:a1:1"])));
  assert!(!cut_turn(&doc, &ended(&["loop:b2:2"])));
  assert!(!cut_turn(&doc, &ended(&[])));
  doc.resends = 0;
  assert!(!cut_turn(&doc, &ended(&["loop:a1:2"])));
}

#[test]
fn a_stale_write_cannot_mask_an_interrupted_model_request() {
  let submission = |id, state| {
    CommitChange::Submission(SubmissionRecord {
      id: SubmissionId::from_number(id),
      conversation_id: ROOT_CONVERSATION_ID,
      request_id: None,
      state,
    })
  };
  let mut publication = CommitPublication {
    seq: Seq::from_number(1),
    changes: vec![submission(
      1,
      SubmissionState::Write(WriteSubmission::Unanswered {
        reason: "stale".to_owned(),
        detail: None,
      }),
    )],
  };
  assert!(ended_run(&publication).is_none());
  publication.changes.push(submission(
    2,
    SubmissionState::Input(InputSubmission::Unanswered {
      entry: None,
      reason: "request_interrupted".to_owned(),
      detail: None,
    }),
  ));
  assert!(!ended_run(&publication).expect("failed turn").aborted);
}
