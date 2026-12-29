use super::{Deadline, End, Ready, Wait};

/// The compiled core is reached: the open, an empty poll, then the
/// event and the cancel ready at once (the rule itself is pinned by
/// `laws/wait.bend`).
#[test]
fn the_wait_runs_in_the_core() {
  let (mut wait, opened) = Wait::open(Deadline::Set);
  let polls = [
    wait.poll(Ready::default()),
    wait.poll(Ready {
      work: true,
      cancel: true,
      deadline: false,
    }),
    wait.poll(Ready {
      deadline: true,
      ..Ready::default()
    }),
  ];
  assert_eq!((opened, polls), (None, [None, Some(End::Work), None]));
}
