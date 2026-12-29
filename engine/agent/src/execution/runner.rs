#[cfg(test)]
mod tests;

use eukhe_types::shell::ShellEffects;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Runner {
  pub(crate) caps: ShellEffects,
  pub(crate) gate: Gate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
  EachStep,
  EachCall,
}
