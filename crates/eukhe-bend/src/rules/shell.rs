use eukhe_types::shell::{ShellEffect, ShellEffects};

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// One part of a step as its verdict reads it (`bend/tools.bend` `Piece`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepPart {
  /// The part's own effects (the command table's, a target class's).
  pub own: ShellEffects,
  /// Whether the part names a path that is or holds a secret.
  pub names_secret: bool,
  /// Whether the part writes an own path: eukhe's own config and
  /// credentials, the session record, a protected file of a check.
  pub writes_own: bool,
}

/// Whether a step runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  /// It runs, unasked.
  Runs,
  /// A part writes an own path: the step and every later step of the
  /// script do not run.
  Refused,
}

/// The effects of a step made of `parts` (every effect of every part; the
/// secret effect only from a part that names a secret path) and whether it
/// runs: refused exactly when a part writes an own path (`Tl.pieces.effs`,
/// `Tl.verdict`).
#[must_use]
pub fn verdict(parts: &[StepPart]) -> (ShellEffects, Verdict) {
  let mut request = Writer::new();
  request.tag(3);
  // bend/wire_flat.bend: each part is its two flags and its codes, each
  // item written as 1 + item, the part ending with 0.
  let items: usize = parts.iter().map(|part| 3 + part.own.iter().count()).sum();
  request.count(items);
  for part in parts {
    request.nat(1 + u64::from(part.names_secret));
    request.nat(1 + u64::from(part.writes_own));
    for effect in part.own.iter() {
      request.nat(1 + u64::from(effect.code()));
    }
    request.nat(0);
  }
  Entry::Shell.evaluate(&mut request, |reader| {
    let effects = read_effects(reader)?;
    let verdict = reader.choice("a step's verdict", &[Verdict::Runs, Verdict::Refused])?;
    Ok((effects, verdict))
  })
}

/// The effects of the codes in a step verdict or tool roster.
pub(super) fn read_effects(reader: &mut Reader<'_>) -> Result<ShellEffects, WireError> {
  let mut effects = ShellEffects::NONE;
  for _ in 0..reader.count()? {
    let code = reader.tag_of(7, "an effect code")?;
    effects.insert(ShellEffect::ALL[code as usize]);
  }
  Ok(effects)
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
