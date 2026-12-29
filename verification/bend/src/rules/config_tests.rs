use super::{leaves, limits, merge, project, rmw, Edit, InFlight, Lim, Outcome, Read, Trust, Val};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  let path = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
  assert_eq!(
    (
      rmw(Read::Parsed(vec![("a", 1), ("b", 2)]), Edit::Set("a", 3)),
      rmw(Read::Parsed(vec![("a", 1), ("b", 2)]), Edit::Set("c", 3)),
      rmw(Read::<&str, u8>::Broken, Edit::Delete("a")),
      leaves(&[(0, Outcome::Good), (1, Outcome::Undeclared)]),
      limits(
        InFlight::Map(&[(0, Val::Num(3)), (1, Val::Malformed)]),
        &[0, 1, 2]
      ),
      project(
        Trust::Untrusted,
        vec![(path(&["theme"]), 'a'), (path(&["mcpServers", "x"]), 'b')],
      )
      .unwrap(),
      merge(vec![("g", 1), ("n", 2)], vec![("g", 3), ("p", 4)]),
    ),
    (
      Some(vec![("a", 3), ("b", 2)]),
      Some(vec![("a", 1), ("b", 2), ("c", 3)]),
      None,
      (vec![0], vec![1]),
      vec![Lim::Cap(3), Lim::Cap(1), Lim::Unlimited],
      (
        vec![(path(&["theme"]), 'a')],
        vec!["mcpServers".to_string()]
      ),
      vec![("g", 3), ("n", 2), ("p", 4)],
    )
  );
}
