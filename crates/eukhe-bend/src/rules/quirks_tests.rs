use super::{Book, Layer, Query, Rule, Verdict};

/// The compiled core answers: a rulebook that compiles answers the
/// highest layer that applies; one with a clash and an unknown
/// directive opens no book and names both.
#[test]
fn the_core_compiles_and_looks_up() {
  let rule = |layer, target, directive, value| Rule {
    layer,
    target,
    directive,
    value,
  };
  let (book, verdicts) = Book::open(
    &[0, 1],
    &[
      rule(Layer::Family, 1, 0, 5),
      rule(Layer::Model, 2, 0, 7),
      rule(Layer::Host, 3, 1, 9),
    ],
  )
  .unwrap();
  let mut book = book.unwrap();
  let query = Query {
    family: 1,
    model: 2,
    host: 0,
  };
  assert_eq!(
    (
      verdicts,
      book.lookup(query, 0).unwrap(),
      book.lookup(query, 1).unwrap(),
    ),
    (vec![Verdict::Fine; 3], Some(7), None)
  );
  let (book, verdicts) = Book::open(
    &[0],
    &[
      rule(Layer::Model, 2, 0, 7),
      rule(Layer::Model, 2, 0, 8),
      rule(Layer::Host, 3, 4, 1),
    ],
  )
  .unwrap();
  assert!(book.is_none());
  assert_eq!(
    verdicts,
    vec![
      Verdict::ClashesWith(1),
      Verdict::Fine,
      Verdict::UnknownDirective
    ]
  );
}
