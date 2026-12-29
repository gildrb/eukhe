use super::*;

fn request(task: &str) -> NodeRequest {
  NodeRequest {
    context: "<chat>\n0+1|a\n1+1|b\n2+1|c\n3+1|d\n</chat>".to_string(),
    task: task.to_string(),
    input: String::new(),
  }
}

fn part(i: u64) -> Part {
  Part { l: 0, i }
}

/// The first call on a new prefix writes it alone; the rest go once
/// it is done, and later calls on the warm prefix go at once. A failed
/// writer hands the prefix to the first waiter.
#[test]
fn one_call_writes_a_new_prefix_and_the_others_wait_for_it() {
  let mut gate = PrefixGate::default();
  let key = prefix_key(&request("t0"));
  let admitted = [
    gate.admit(key, part(0), request("t0")),
    gate.admit(key, part(1), request("t1")),
    gate.admit(key, part(2), request("t2")),
  ];
  let after_failure = gate.finished(part(0), false);
  let after_write = gate.finished(part(1), true);
  let warm = gate.admit(key, part(3), request("t3"));
  assert_eq!(
    (admitted, after_failure, after_write, warm),
    (
      [Some(request("t0")), None, None],
      vec![(part(1), request("t1"))],
      vec![(part(2), request("t2"))],
      Some(request("t3"))
    )
  );
}

/// The key is the view's marked piece: a task or an unmarked tail does
/// not change it.
#[test]
fn the_key_follows_the_marked_piece() {
  let base = request("a");
  let other_tail = NodeRequest {
    context: "<chat>\n0+1|a\n1+1|b\n2+1|c\n3+1|d\n4+1|e\n</chat>".to_string(),
    task: "b".to_string(),
    input: String::new(),
  };
  let other_block = NodeRequest {
    context: "<chat>\n0+2|ab\n2+1|c\n3+1|d\n4+1|e\n</chat>".to_string(),
    task: "a".to_string(),
    input: String::new(),
  };
  let key = prefix_key(&base);
  assert_eq!(
    [
      prefix_key(&other_tail) == key,
      prefix_key(&other_block) == key,
    ],
    [true, false]
  );
}
