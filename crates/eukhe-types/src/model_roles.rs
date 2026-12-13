//! The model roles the `/model` hub sets: one per setting that names a
//! model. A role's [`id`](ModelRole::id) is its `/model <role>` subcommand.

/// One model role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelRole {
    /// The session's chat model and the default for new sessions.
    Chat,
    /// The memory compactor (`memory.model`).
    Memory,
    /// Compaction and summaries (`auxiliaryModel`).
    Auxiliary,
    /// Turns that carry images (`imageModel`).
    Image,
    /// Subagents without an explicit model (`subagentDefaultModel`).
    Subagent,
    /// The main session's worker (`workerModel`, else `modelRoles.all`;
    /// both unset: the parent session's model).
    Worker,
    /// The phone gateway (`gateway.signal.model`).
    Gateway,
    /// `rlm.query` calls (`rlm.queryModel`).
    Query,
    /// Session titles (`modelRoles.tiny`).
    Titles,
    /// The judge (`modelRoles.judge`).
    Judge,
    /// Translation (`modelRoles.translate`).
    Translate,
    /// Speech synthesis (`modelRoles.speech`).
    Speech,
    /// Dictation (`modelRoles.dictation`).
    Dictation,
}

/// The models a role group accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelRoleGroup {
    /// Remote or local chat models.
    Chat,
    /// Local catalog models of the role.
    Local,
}

impl ModelRole {
    /// Every role, in hub order.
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

    /// The role's id: its `/model` subcommand.
    #[must_use]
    pub const fn id(self) -> &'static str {
        self.details().0
    }

    /// The role's label in the hub.
    #[must_use]
    pub const fn label(self) -> &'static str {
        self.details().1
    }

    /// The models the role accepts.
    #[must_use]
    pub const fn group(self) -> ModelRoleGroup {
        self.details().2
    }

    /// The role with `id`, if any.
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
