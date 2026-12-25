use std::path::{Path, PathBuf};

use eukhe_bend::rules::agent_tree::Patch;

const CHANGED: u64 = 1;

#[must_use]
pub fn unit_of(units: &[String], path: &Path) -> Option<usize> {
  units
    .iter()
    .enumerate()
    .filter(|(_, unit)| path.starts_with(unit.as_str()))
    .max_by_key(|(_, unit)| Path::new(unit.as_str()).components().count())
    .map(|(index, _)| index)
}

#[must_use]
pub fn unit_patch(units: &[String], changed: &[PathBuf]) -> Patch {
  let mut patch = vec![None; units.len()];
  for unit in changed.iter().filter_map(|path| unit_of(units, path)) {
    patch[unit] = Some(CHANGED);
  }
  patch
}
