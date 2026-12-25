use super::*;

#[test]
fn sizes_round_trip_by_name() {
  let names: Vec<Option<WorkflowSize>> = WorkflowSize::ALL
    .iter()
    .map(|size| WorkflowSize::parse(size.as_str()))
    .collect();
  assert_eq!(
    names,
    WorkflowSize::ALL
      .iter()
      .copied()
      .map(Some)
      .collect::<Vec<_>>()
  );
  assert_eq!(WorkflowSize::parse("huge"), None);
  for (size, word) in [
    (WorkflowSize::Small, "small"),
    (WorkflowSize::Medium, "medium"),
    (WorkflowSize::Large, "large"),
  ] {
    assert_eq!(size.as_str(), word);
    assert_eq!(WorkflowSize::parse(word), Some(size));
  }
}
