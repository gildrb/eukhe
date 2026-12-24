#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelRole {
  Chat,
  Memory,
  Auxiliary,
  Image,
  Subagent,
  Worker,
  Gateway,
  Query,
  Titles,
  Judge,
  Translate,
  Speech,
  Dictation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelRoleGroup {
  Chat,
  Local,
}

impl ModelRole {
  pub const ALL: [Self; 13] = [
    Self::Chat,
    Self::Memory,
    Self::Auxiliary,
    Self::Image,
    Self::Subagent,
    Self::Worker,
    Self::Gateway,
    Self::Query,
    Self::Titles,
    Self::Judge,
    Self::Translate,
    Self::Speech,
    Self::Dictation,
  ];

  const fn details(self) -> (&'static str, &'static str, ModelRoleGroup) {
    use ModelRoleGroup::{Chat, Local};

    match self {
      Self::Chat => ("chat", "Chat (this session, default)", Chat),
      Self::Memory => ("memory", "Memory compactor", Chat),
      Self::Auxiliary => ("auxiliary", "Compaction and summaries", Chat),
      Self::Image => ("image", "Image turns", Chat),
      Self::Subagent => ("subagent", "Subagents", Chat),
      Self::Worker => ("worker", "Worker", Chat),
      Self::Gateway => ("gateway", "Phone gateway", Chat),
      Self::Query => ("query", "rlm.query calls", Chat),
      Self::Titles => ("titles", "Titles", Local),
      Self::Judge => ("judge", "Judge", Local),
      Self::Translate => ("translate", "Translation", Local),
      Self::Speech => ("speech", "Speech", Local),
      Self::Dictation => ("dictation", "Dictation", Local),
    }
  }

  #[must_use]
  pub const fn id(self) -> &'static str {
    self.details().0
  }

  #[must_use]
  pub const fn label(self) -> &'static str {
    self.details().1
  }

  #[must_use]
  pub const fn group(self) -> ModelRoleGroup {
    self.details().2
  }

  #[must_use]
  pub fn from_id(id: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|role| role.id() == id)
  }
}

#[cfg(test)]
mod tests {
  use super::ModelRole;

  #[test]
  fn ids_round_trip_and_are_unique() {
    for role in ModelRole::ALL {
      assert_eq!(ModelRole::from_id(role.id()), Some(role));
    }
    assert_eq!(ModelRole::from_id("tiny"), None);
  }
}
