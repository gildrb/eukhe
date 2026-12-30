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
    self.scoped_positions = self
      .scoped_models
      .iter()
      .filter_map(|key| self.catalog_positions.get(key).copied())
      .collect();
  }

  pub(super) fn active_indices(&self) -> Vec<usize> {
    match self.scope {
      ModelScope::All => (0..self.all_models.len()).collect(),
      ModelScope::Scoped => self.scoped_positions.clone(),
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
