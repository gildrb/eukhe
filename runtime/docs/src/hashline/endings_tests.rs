use super::*;

#[test]
fn runs_group_equal_neighbours() {
  let ends = [
    Some(LineEnding::CrLf),
    Some(LineEnding::CrLf),
    None,
    Some(LineEnding::Lf),
    None,
  ];
  assert_eq!(
    runs(ends.into_iter()),
    [
      EndRun {
        end: Some(LineEnding::CrLf),
        n: 2
      },
      EndRun { end: None, n: 1 },
      EndRun {
        end: Some(LineEnding::Lf),
        n: 1
      },
      EndRun { end: None, n: 1 },
    ]
  );
}
