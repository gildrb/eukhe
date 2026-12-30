use std::time::{Duration, UNIX_EPOCH};

use super::{judge, meet, moved, rows, scan, Cand, Form, Met, Obs, Pick, Plan, Probe, Row, Seen};

/// Each call reaches the compiled rule and reads back its exact answer.
#[test]
fn the_staging_rule_runs_as_the_compiled_core() {
  assert!(moved(false));
  assert!(!moved(true));
  let leftover = ".s1.import-0123456789abcdef0123456789abcdef";
  let seens = [
    Seen {
      name: Some(leftover),
      form: Form::Dir { main: false },
    },
    Seen {
      name: Some("session-1"),
      form: Form::Dir { main: false },
    },
    Seen {
      name: Some("s2"),
      form: Form::Dir { main: true },
    },
  ];
  assert_eq!(meet(&seens), [Met::Leftover, Met::Descend, Met::Keep]);
  let time = |secs| UNIX_EPOCH + Duration::from_secs(secs);
  assert_eq!(
    judge(
      Cand::Dir,
      Probe::Free,
      time(200_000),
      time(113_600),
      &[time(50_000)]
    ),
    Plan::RemoveDirAndLock
  );
  assert_eq!(
    scan(&[
      Seen {
        name: Some("durable-1"),
        form: Form::Dir { main: true },
      },
      Seen {
        name: Some("legacy-1.jsonl"),
        form: Form::File,
      },
    ]),
    [
      Pick::Store("durable-1".to_owned()),
      Pick::Legacy("legacy-1".to_owned())
    ]
  );
  let newer = UNIX_EPOCH + Duration::new(30, 5);
  assert_eq!(
    rows(&[Obs {
      seen: Seen {
        name: Some("a"),
        form: Form::Dir { main: true },
      },
      cwd: Some("/p"),
      times: vec![time(10), newer],
    }]),
    [Row {
      at: 0,
      pick: Pick::Store("a".to_owned()),
      time: newer,
    }]
  );
}
