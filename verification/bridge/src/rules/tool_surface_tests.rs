use super::{build, join, quit, reaches, Schema};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  let joined = join(&[4], 4);
  let left = quit(&[4, 2, 4], 4);
  assert_eq!(
    (
      build(&Schema {
        params: vec![2, 3],
        version: 0,
      }),
      build(&Schema {
        params: vec![2, 0],
        version: 5,
      }),
      joined.clone(),
      left.clone(),
      reaches(&joined, 4),
      reaches(&left, 4),
    ),
    (
      Schema {
        params: vec![0, 2, 3],
        version: 1,
      },
      Schema {
        params: vec![2, 0],
        version: 5,
      },
      vec![4, 4],
      vec![2],
      true,
      false,
    )
  );
}
