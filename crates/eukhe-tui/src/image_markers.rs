use std::collections::{BTreeMap, BTreeSet};

use crate::text_shapes::TextShape;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ImageMarkerShape {
  Marker = 100,
}

impl TextShape for ImageMarkerShape {
  fn id(self) -> u32 {
    self as u32
  }
}

pub fn format_image_marker(id: u64) -> String {
  format!("[image #{id}]")
}

pub fn image_marker_ids(text: &str) -> Vec<u64> {
  ImageMarkerShape::Marker
    .captures_iter(text)
    .into_iter()
    .filter_map(|captures| {
      captures
        .get(1)?
        .parse::<u64>()
        .ok()
        .filter(|id| *id < (1u64 << 53))
    })
    .collect()
}

pub fn collect_marked_images<'a, T>(
  pending: &'a BTreeMap<u64, T>,
  text: &str,
) -> Vec<(u64, &'a T)> {
  if pending.is_empty() {
    return Vec::new();
  }
  let present: BTreeSet<u64> = image_marker_ids(text).into_iter().collect();
  pending
    .iter()
    .filter(|(id, _)| present.contains(id))
    .map(|(id, image)| (*id, image))
    .collect()
}

pub fn evict_images_to_budget<T>(
  images: &mut BTreeMap<u64, T>,
  size_of: impl Fn(&T) -> usize,
  max_bytes: usize,
  keep: &BTreeSet<u64>,
) {
  let mut total: usize = images.values().map(&size_of).sum();
  images.retain(|key, value| {
    if total <= max_bytes || keep.contains(key) {
      return true;
    }
    total = total.saturating_sub(size_of(value));
    false
  });
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn marker_format_round_trips() {
    assert_eq!(format_image_marker(3), "[image #3]");
    assert_eq!(
      image_marker_ids("a [image #1] b [image #2] [image #1]"),
      vec![1, 2, 1]
    );
    assert_eq!(image_marker_ids("no markers").len(), 0);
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
}
