use std::collections::{BTreeMap, BTreeSet};

use crate::text_shapes::TextShape;

/// The marker shape. Its discriminant is its global shape id (100 plus its
/// index in `bend/image_marker_shapes.bend` `table`; `laws/image_marker_shapes.bend`);
/// above it, the regex it replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ImageMarkerShape {
  /// `\[image #(\d+)\]`
  Marker = 100,
}

impl TextShape for ImageMarkerShape {
  fn id(self) -> u32 {
    self as u32
  }
}

/// The marker text inserted into the editor for pasted image `id`.
pub fn format_image_marker(id: u64) -> String {
  format!("[image #{id}]")
}

/// Marker ids that appear in `text`, in order of appearance.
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

/// Images from `pending` whose marker still appears in `text`, in paste
/// order (the map's insertion order). Each image is returned at most once
/// even if its marker is duplicated in the text.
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

/// Evict oldest entries (insertion order) from `images` until the total of
/// `size_of` is within `max_bytes`. Ids in `keep` are never evicted, so an
/// image whose marker is still live retains its bytes even if that holds
/// the total above the cap.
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
