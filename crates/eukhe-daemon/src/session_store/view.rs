//! The loaded-session view (moved with its concern): the branch walks,
//! the window/settings reads, the compacted message fold and its scalars,
//! and the wire-shape message helpers.

use crate::types::{message_role, MessageRole};

use super::{json, EntryType, MessageWindowScalars, SessionEntry, SessionFile, Value};

/// Whether `entry` is the session's Anthropic subscription warning shown
/// marker: a `custom` row carrying
/// [`eukhe_core::session::ANTHROPIC_WARNING_SHOWN_CUSTOM_TYPE`] with
/// `data.shown == true` (the once-per-session-lifecycle gate's persisted
/// state).
pub(crate) fn is_warning_shown_row(entry: &SessionEntry) -> bool {
    entry.type_ == EntryType::Custom
        && entry.fields.get("customType").and_then(Value::as_str)
            == Some(eukhe_core::session::ANTHROPIC_WARNING_SHOWN_CUSTOM_TYPE)
        && entry
            .fields
            .get("data")
            .and_then(|data| data.get("shown"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

impl SessionFile {
    /// Whether this session has already drawn the Anthropic subscription
    /// ban-risk warning (the once-per-session-lifecycle gate): hydrated from
    /// the persisted marker row at open; `get_state` serves it as
    /// `SessionSummary::anthropic_warning_shown`.
    #[must_use]
    pub fn anthropic_warning_shown(&self) -> bool {
        self.anthropic_warning_shown
    }

    #[must_use]
    pub fn entries(&self) -> &[SessionEntry] {
        &self.entries
    }

    #[must_use]
    pub fn entry(&self, id: &str) -> Option<&SessionEntry> {
        self.by_id.get(id).map(|&index| &self.entries[index])
    }

    #[must_use]
    pub fn leaf_id(&self) -> Option<&str> {
        self.leaf_id.as_deref()
    }

    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.header.id
    }

    /// The header's RLM depth (TS `sessionManager.getHeader()?.rlmDepth`):
    /// a resumed session inherits its persisted depth when the create
    /// payload does not carry one (TS `config.rlmDepth ?? header.rlmDepth`).
    #[must_use]
    pub fn rlm_depth(&self) -> Option<u32> {
        self.header
            .rlm_depth
            .and_then(|depth| u32::try_from(depth).ok())
    }

    /// Walk the leaf-to-root entry path (the active branch). A corrupt
    /// file can hold a parent cycle; the walk must terminate anyway (the
    /// same guard `build_session_context` has).
    #[must_use]
    pub fn branch(&self) -> Vec<&SessionEntry> {
        let mut path = self.active_rows().collect::<Vec<_>>();
        path.reverse();
        path
    }

    /// Walk the strict leaf-to-root chain, restricted to the loaded window.
    pub(super) fn active_rows(&self) -> impl Iterator<Item = &SessionEntry> {
        self.ancestor_positions(|_| None)
            .take_while(|&position| {
                self.window.as_ref().is_none_or(|window| {
                    position >= window.loaded_entries
                        || window.retained_ids.contains(&self.entries[position].id)
                })
            })
            .map(|position| &self.entries[position])
    }

    /// The leaf-to-root walk with parent gaps bridged: a session file can
    /// carry a parent id that was minted but never persisted (one lost
    /// append). At a gap the walk continues from the gap entry's file
    /// predecessor — the last entry that reached the file, and the gap
    /// entry's true parent whenever the writer persisted anything after a
    /// branch move (a `branch_summary` marker chains from the moved-to
    /// entry, so the abandoned fork stays out). A gap directly after an
    /// unmarked `branch_to` is indistinguishable from a plain chain gap —
    /// the minted parent id is simply absent from the file — so the walk
    /// keeps the persisted chain rather than dropping spend the session
    /// really logged. The strict [`Self::branch`] stays the model-facing
    /// truth (a gap really truncates the rebuilt context); this walk
    /// serves the cumulative usage accounting (`get_session_stats`, the
    /// /context totals). Forks resolve by parent id; only a missing
    /// parent bridges.
    #[must_use]
    pub fn branch_bridged(&self) -> Vec<&SessionEntry> {
        self.bridged(|position| &self.entries[position])
    }

    fn bridged<T>(&self, project: impl Fn(usize) -> T) -> Vec<T> {
        let mut branch = self
            .ancestor_positions(|position| position.checked_sub(1))
            .map(project)
            .collect::<Vec<_>>();
        branch.reverse();
        branch
    }

    /// [`Self::branch_bridged`] as file positions — the accounting walks
    /// (the compaction-kept region of `get_session_stats`) restrict the
    /// chain by file position.
    pub(crate) fn branch_bridged_positions(&self) -> Vec<usize> {
        self.bridged(std::convert::identity)
    }

    /// Parents resolve by id. Only an explicit but missing parent can
    /// invoke the accounting bridge; a root always ends the walk.
    fn ancestor_positions<'a>(
        &'a self,
        missing_parent: impl Fn(usize) -> Option<usize> + 'a,
    ) -> impl Iterator<Item = usize> + 'a {
        let mut seen = std::collections::HashSet::new();
        let leaf = self.leaf_id().and_then(|id| self.by_id.get(id).copied());
        std::iter::successors(leaf, move |&position| {
            let parent = self.entries[position].parent_id.as_ref()?;
            self.by_id
                .get(parent)
                .copied()
                .or_else(|| missing_parent(position))
        })
        .take_while(move |&position| seen.insert(position))
    }

    /// The model in effect at the retained-window boundary (the newest
    /// `model_change` in the discarded prefix; `None` on a full-history
    /// load): the per-model cost fold seeds its timeline with it, so
    /// retained rows before the branch's first in-window `model_change`
    /// bill on the boundary's model instead of the leaf's.
    pub(crate) fn window_boundary_model(&self) -> Option<&(String, String)> {
        self.window.as_ref()?.boundary_model.as_ref()
    }
    /// Session name from the latest `session_info` entry.
    pub fn session_name(&self) -> Option<&str> {
        self.entries()
            .iter()
            .rev()
            .find(|entry| entry.type_ == EntryType::SessionInfo)
            .and_then(|entry| entry.fields.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// Lifecycle state from the latest `session_state` entry.
    pub fn state(&self) -> Option<String> {
        self.entries()
            .iter()
            .rev()
            .find(|entry| entry.type_ == EntryType::SessionState)
            .and_then(|entry| entry.fields.get("state"))
            .and_then(|state| state.get("status"))
            .and_then(Value::as_str)
            .map(normalize_state_status)
    }

    /// The branch's conversation, compacted view first (port of the TS
    /// `buildSessionContext` fold): when the branch holds a compaction, the
    /// read starts at a `compactionSummary` message, followed by the
    /// retained messages from `firstKeptEntryId`, then everything appended
    /// after the compaction. Without a compaction this is the plain
    /// message list.
    #[must_use]
    pub fn messages(&self) -> Vec<Value> {
        let mut messages = Vec::new();
        self.walk_message_values(|message| messages.push(message.into_owned()));
        messages
    }

    /// The summary scalars the TS `summaryForActiveSession` fold derives
    /// from the windowed message sequence — the newest message timestamp
    /// (the last message in fold order that carries one, matching the
    /// fold's reverse scan) and the window's message count — without
    /// materializing the transcript. One borrowed walk of the same
    /// sequence [`Self::messages`] folds, so the scan can never disagree
    /// with the materialized fold.
    #[must_use]
    pub fn scan_message_scalars(&self) -> MessageWindowScalars {
        let mut scalars = MessageWindowScalars::default();
        self.walk_message_values(|message| {
            scalars.message_count += 1;
            if let Some(timestamp) = crate::types::message_timestamp_ms(&message) {
                scalars.last_timestamp_ms = Some(timestamp);
            }
        });
        scalars
    }

    /// The windowed message sequence behind [`Self::messages`]: `message`
    /// rows borrow their persisted message; `custom_message` rows rejoin as
    /// their wire message form (`role: "custom"`), the shape TS sessions
    /// keep in `agent.state.messages`; a compaction window prepends its
    /// summary message and keeps `firstKeptEntryId` onward (the id is only
    /// recognized on a message-bearing row, matching the fold), then
    /// everything appended after the compaction. Every consumer — the
    /// materialized fold and the scalar scan — derives from this one walk,
    /// so the two can never disagree on the sequence.
    fn walk_message_values<'a>(&'a self, mut visit: impl FnMut(std::borrow::Cow<'a, Value>)) {
        let branch = self.branch();
        let mut visible = branch.as_slice();
        if let Some(position) = branch
            .iter()
            .rposition(|entry| entry.type_ == EntryType::Compaction)
        {
            let compaction = branch[position];
            let first_kept = compaction
                .fields
                .get("firstKeptEntryId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // Only a message-bearing row can start the retained prefix.
            // Count its messages without materializing custom payloads.
            let start = branch[..position]
                .iter()
                .position(|entry| entry.id == first_kept && branch_message(entry).is_some())
                .unwrap_or(position);
            let retained_count = branch[start..position]
                .iter()
                .filter_map(|entry| branch_message(entry))
                .count();
            visit(std::borrow::Cow::Owned(compaction_summary_message(
                compaction,
                retained_count,
            )));
            // Compaction itself bears no message, so the retained prefix
            // and the appended tail are one continuous walk.
            visible = &branch[start..];
        }
        for message in visible.iter().filter_map(|entry| branch_message(entry)) {
            visit(message.wire_value());
        }
    }

    #[must_use]
    pub fn message_count(&self) -> usize {
        let (loaded, count) = self.window.as_ref().map_or((0, 0), |window| {
            (window.loaded_entries, window.message_count)
        });
        count
            + self.entries[loaded..]
                .iter()
                .filter(|entry| entry.type_ == EntryType::Message)
                .count()
    }

    pub fn first_message(&self) -> Option<String> {
        if let Some(window) = &self.window {
            return window.first_message.clone();
        }
        self.entries
            .iter()
            .filter(|e| e.type_ == EntryType::Message)
            .filter_map(|e| e.fields.get("message"))
            .find(|m| message_role(m) == Some(MessageRole::User))
            .map(message_text)
            .filter(|t| !t.is_empty())
    }

    /// True when the session holds user-meaningful persisted content (port of
    /// `hasUserContent`): the default model/thinking/service-tier creation
    /// prefix is skipped.
    #[must_use]
    pub fn has_user_content(&self) -> bool {
        let mut content = self
            .entries
            .iter()
            .map(|entry| &entry.type_)
            .filter(|type_| type_.is_content())
            .peekable();
        for prefix in [
            EntryType::ModelChange,
            EntryType::ThinkingLevelChange,
            EntryType::ServiceTierChange,
        ] {
            content.next_if(|type_| **type_ == prefix);
        }
        content.next().is_some()
    }
}

/// Both counting and visiting use the same borrowed message projection.
/// Only a visit constructs the wire form of a custom message.
enum BranchMessage<'a> {
    Stored(&'a Value),
    Custom(&'a SessionEntry),
}

impl<'a> BranchMessage<'a> {
    fn wire_value(self) -> std::borrow::Cow<'a, Value> {
        match self {
            Self::Stored(message) => std::borrow::Cow::Borrowed(message),
            Self::Custom(entry) => {
                let mut message = entry.fields.clone();
                if let Some(object) = message.as_object_mut() {
                    object.insert("role".to_string(), Value::String("custom".to_string()));
                    object.insert(
                        "timestamp".to_string(),
                        Value::String(entry.timestamp.clone()),
                    );
                }
                std::borrow::Cow::Owned(message)
            }
        }
    }
}

fn branch_message(entry: &SessionEntry) -> Option<BranchMessage<'_>> {
    match &entry.type_ {
        EntryType::Message => entry.fields.get("message").map(BranchMessage::Stored),
        EntryType::CustomMessage => Some(BranchMessage::Custom(entry)),
        EntryType::Session
        | EntryType::Custom
        | EntryType::ModelChange
        | EntryType::ThinkingLevelChange
        | EntryType::ServiceTierChange
        | EntryType::SessionInfo
        | EntryType::SessionState
        | EntryType::Label
        | EntryType::Compaction
        | EntryType::BranchSummary
        | EntryType::ChildUsageAttributed
        | EntryType::Other(_) => None,
    }
}

/// The `compactionSummary` message a compaction fold starts with (TS
/// `createCompactionSummaryMessage`).
fn compaction_summary_message(entry: &SessionEntry, retained_count: usize) -> Value {
    let timestamp = crate::util::iso_to_unix_ms(&entry.timestamp).unwrap_or(0);
    // TS `createCompactionSummaryMessage` key order: role, summary,
    // tokensBefore, retainedMessageCount, customInstructions?, timestamp.
    // The JSON map preserves insertion order, so the optional key inserts
    // before `timestamp`.
    let mut message = json!({
        "role": "compactionSummary",
        "summary": entry.fields.get("summary").cloned().unwrap_or_default(),
        "tokensBefore": entry.fields.get("tokensBefore").cloned().unwrap_or_else(|| json!(0)),
        "retainedMessageCount": retained_count as u64,
    });
    if let Some(custom_instructions) = entry.fields.get("customInstructions") {
        message["customInstructions"] = custom_instructions.clone();
    }
    message["timestamp"] = json!(timestamp);
    message
}

pub(super) fn message_text(message: &Value) -> String {
    crate::types::message_text(message)
}

pub(super) fn normalize_state_status(status: &str) -> String {
    match status {
        "hidden" | "sleep" => "archived".to_string(),
        other => other.to_string(),
    }
}
