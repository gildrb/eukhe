#[cfg(test)]
mod tests;

use eukhe_types::shell::ShellEffects;

/// A tool that runs code: what the code may do, and how it is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Runner {
  /// Every effect the code the tool runs may have.
  pub(crate) caps: ShellEffects,
  /// How the code's effects are judged.
  pub(crate) gate: Gate,
}

/// How a runner's effects are judged (irreversible or not, own writes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
  /// Each step on its own (the `bash` tool, through `eukhe_shell`).
  EachStep,
  /// The call as a whole, by the tool's caps, before any of its code
  /// runs (the `python` tool).
  EachCall,
}
