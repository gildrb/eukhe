use super::*;

/// Each decision comes from the compiled core: a line opens, reads an
/// over-long reply, then a shorter one that fits; a failed call of a
/// node with no failures left builds it.
#[test]
fn the_compactor_decisions_come_from_the_compiled_core() {
  let Next::Asks(line) = open(5) else {
    panic!("a line of 5 tries asks");
  };
  let Next::Asks(follow_up) = line.read(512, Reply::Says(700)) else {
    panic!("an over-long first reply asks again");
  };
  assert_eq!(
    (
      follow_up,
      follow_up.read(512, Reply::Says(512)),
      follow_up.read(512, Reply::Erred),
      Pend::Owed(0).after(Outcome::Failed),
      Pend::Owed(2).after(Outcome::Disk),
    ),
    (
      Line {
        left: 4,
        made: 1,
        best: Some(700)
      },
      Next::Ends {
        calls: 2,
        fin: Fin::Whole
      },
      Next::Ends {
        calls: 2,
        fin: Fin::Lost
      },
      Pend::Made,
      Pend::Owed(2),
    )
  );
}
