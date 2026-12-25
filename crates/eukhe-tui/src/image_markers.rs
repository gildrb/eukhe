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
#[path = "image_markers_tests.rs"]
mod tests;
