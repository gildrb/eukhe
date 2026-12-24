use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::effects::EffectClass;
use crate::path_policy::PathClass;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellEffect {
  Read,
  Write,
  Exec,
  Net,
  Outside,
  Protected,
  Secret,
}

impl ShellEffect {
  pub const ALL: [Self; 7] = [
    Self::Read,
    Self::Write,
    Self::Exec,
    Self::Net,
    Self::Outside,
    Self::Protected,
    Self::Secret,
  ];

  #[must_use]
  pub fn as_str(self) -> &'static str {
    EffectClass::of_shell_effect(self).as_str()
  }

  #[must_use]
  pub fn code(self) -> u8 {
    EffectClass::of_shell_effect(self).code()
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ShellEffects(u8);

impl ShellEffects {
  pub const NONE: Self = Self(0);

  #[must_use]
  pub fn of(effects: &[ShellEffect]) -> Self {
    effects
      .iter()
      .fold(Self::NONE, |set, &effect| set.with(effect))
  }

  #[must_use]
  pub fn with(self, effect: ShellEffect) -> Self {
    Self(self.0 | 1 << effect.code())
  }

  pub fn insert(&mut self, effect: ShellEffect) {
    *self = self.with(effect);
  }

  #[must_use]
  pub fn union(self, other: Self) -> Self {
    Self(self.0 | other.0)
  }

  #[must_use]
  pub fn contains(self, effect: ShellEffect) -> bool {
    self.0 & 1 << effect.code() != 0
  }

  pub fn iter(self) -> impl Iterator<Item = ShellEffect> {
    ShellEffect::ALL
      .into_iter()
      .filter(move |&effect| self.contains(effect))
  }

  #[must_use]
  pub fn names(self) -> String {
    self
      .iter()
      .map(ShellEffect::as_str)
      .collect::<Vec<_>>()
      .join("+")
  }

  #[must_use]
  pub fn write_to(class: PathClass) -> Self {
    match class {
      PathClass::Inside => Self::of(&[ShellEffect::Write]),
      PathClass::Outside => Self::of(&[ShellEffect::Write, ShellEffect::Outside]),
      PathClass::Protected => Self::of(&[ShellEffect::Write, ShellEffect::Protected]),
      PathClass::Secret => Self::of(&[ShellEffect::Write, ShellEffect::Secret]),
    }
  }

  #[must_use]
  pub fn read_of(class: PathClass) -> Self {
    match class {
      PathClass::Secret => Self::of(&[ShellEffect::Read, ShellEffect::Secret]),
      PathClass::Inside | PathClass::Outside | PathClass::Protected => {
        Self::of(&[ShellEffect::Read])
      }
    }
  }
}

impl Serialize for ShellEffects {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(self.iter())
  }
}

impl<'de> Deserialize<'de> for ShellEffects {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    Ok(Self::of(&Vec::<ShellEffect>::deserialize(deserializer)?))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn effects_round_trip_as_names_in_code_order() {
    let set = ShellEffects::of(&[ShellEffect::Secret, ShellEffect::Net, ShellEffect::Write]);
    let json = serde_json::to_value(set).unwrap();
    assert_eq!(json, serde_json::json!(["write", "net", "secret"]));
    assert_eq!(serde_json::from_value::<ShellEffects>(json).unwrap(), set);
  }
}
