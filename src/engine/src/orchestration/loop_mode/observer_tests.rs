use eukhe_durable::types::ROOT_CONVERSATION_ID;

use super::{cut_turn, EndedRun, LoopDoc};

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
