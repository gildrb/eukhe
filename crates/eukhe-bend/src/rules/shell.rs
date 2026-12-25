use eukhe_types::shell::{ShellEffect, ShellEffects};

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepPart {
  pub own: ShellEffects,
  pub names_secret: bool,
  pub writes_own: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  Runs,
  Refused,
}

#[must_use]
pub fn verdict(parts: &[StepPart]) -> (ShellEffects, Verdict) {
  let mut request = Writer::new();
  request.tag(3);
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
