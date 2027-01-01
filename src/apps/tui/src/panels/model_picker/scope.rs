use super::ModelPicker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelScope {
  All,
  Scoped,
}

impl ModelPicker {
  pub(crate) fn scoped_side(&self) -> bool {
    matches!(self.scope, ModelScope::Scoped)
  }

  pub(crate) fn has_scoped_models(&self) -> bool {
    !self.scoped_models.is_empty()
  }

  pub(crate) fn resolve_scope_positions(&mut self) {
    if self.scoped_models.is_empty() {
      return;
    }
    let mut positions = std::collections::HashMap::with_capacity(self.catalog_order.len());
    for &index in &self.catalog_order {
      positions.entry(self.key_at(index)).or_insert(index);
    }
    self.scoped_positions = self
      .scoped_models
      .iter()
      .filter_map(|key| positions.get(key.as_str()).copied())
      .collect();
  }

  pub(super) fn active_indices(&self) -> &[usize] {
    match self.scope {
      ModelScope::All => &self.catalog_order,
      ModelScope::Scoped => &self.scoped_positions,
    }
  }

  pub(super) fn select_current_or_top(&mut self) {
    self.selected = self
      .filtered
      .iter()
      .position(|&index| self.is_current(&self.all_models[index]))
      .unwrap_or(0);
  }
}
