use super::{cursor_id, start, After, Cursor, Id, Mark, Order, Start};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  assert_eq!(
    start(
      Some(Order::Descending),
      Some(Cursor {
        after: After::Safe,
        mark: Mark::Ascending
      }),
      Order::Ascending
    )
    .unwrap(),
    Start::Refused(
      "The cursor continues a ascending scan; the query asks for descending".to_string()
    )
  );
  assert_eq!(
    start(None, None, Order::Descending).unwrap(),
    Start::Begin {
      order: Order::Descending,
      after: false
    }
  );
  assert_eq!(cursor_id(Some(After::Safe)).unwrap(), Id::After);
}
