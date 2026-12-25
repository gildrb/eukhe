use super::*;

#[test]
fn marker_format_round_trips() {
  assert_eq!(format_image_marker(3), "[image #3]");
  assert_eq!(
    image_marker_ids("a [image #1] b [image #2] [image #1]"),
    vec![1, 2, 1]
  );
  assert_eq!(image_marker_ids("no markers").len(), 0);
  // Non-numeric and unsafe-integer ids are not markers.
  assert_eq!(image_marker_ids("[image #x] [image #1.5]").len(), 0);
}

#[test]
fn collect_returns_pending_images_in_paste_order_once() {
  let mut pending = BTreeMap::new();
  pending.insert(2, "second");
  pending.insert(1, "first");
  pending.insert(3, "dropped");
  let collected = collect_marked_images(&pending, "text [image #1] more [image #2] [image #1]");
  assert_eq!(collected, vec![(1, &"first"), (2, &"second")]);
  assert_eq!(collect_marked_images(&pending, "").len(), 0);
}

#[test]
fn eviction_respects_keep_set_and_budget() {
  let mut images = BTreeMap::new();
  images.insert(1, 100);
  images.insert(2, 100);
  images.insert(3, 100);
  let mut keep = BTreeSet::new();
  keep.insert(3);
  evict_images_to_budget(&mut images, |v| *v, 250, &keep);
  // 300 > 250: oldest (1) evicts; 2 and 3 stay (3 is kept, 200 <= 250).
  assert_eq!(images.keys().copied().collect::<Vec<_>>(), vec![2, 3]);
}

#[test]
fn eviction_can_keep_total_above_cap_when_all_are_live() {
  let mut images = BTreeMap::new();
  images.insert(1, 1000);
  let keep: BTreeSet<u64> = [1].into_iter().collect();
  evict_images_to_budget(&mut images, |v| *v, 10, &keep);
  assert_eq!(images.len(), 1);
}
