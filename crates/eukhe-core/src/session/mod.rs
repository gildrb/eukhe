//! Session entry parsing, migration, context reconstruction, and tree.
pub mod discovery;
pub mod manager;
pub mod manager_ext;
pub mod tree;
pub mod window;
mod window_cache;

use std::collections::HashMap;

use eukhe_types::session::EntryBase;
use eukhe_types::session::{
    AgentMessage, CompactionSummaryMessage, CustomMessage, CustomMessageEntry, FileEntry,
};
use eukhe_types::JsonMap;

/// Current on-disk session format version.
pub const CURRENT_SESSION_VERSION: u32 = 3;

/// `custom` entry `customType` marking that this session has already drawn
/// the Anthropic subscription ban-risk warning (operator directive
/// 2026-09-29: the warning fires once per session LIFECYCLE, not once per
/// TUI instance — the shown-state persists in the session's own durable
/// store, so a reattach or a resume of
/// the same session reads the row and skips the warning; a genuinely new
/// session, or a fresh auth landing, shows it once). The row's `data` is
/// `{ "shown": true }`.
pub const ANTHROPIC_WARNING_SHOWN_CUSTOM_TYPE: &str = "anthropic_subscription_warning_shown";

/// ISO-8601 timestamp -> unix milliseconds (best effort, UTC assumed).
#[must_use]
pub fn timestamp_to_millis(timestamp: &str) -> u64 {
    // Accept common forms: with/without fractional seconds and Z/offset.
    timeparse(timestamp).unwrap_or(0)
}

fn timeparse(timestamp: &str) -> Option<u64> {
    // Minimal ISO-8601 parser for the formats the product writes:
    // YYYY-MM-DDTHH:MM:SS(.fff)?(Z|+HH:MM|+HHMM)?
    let bytes = timestamp.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        std::str::from_utf8(&bytes[from..to]).ok()?.parse().ok()
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    // days from civil epoch
    let days = civil_days(year, month, day)?;
    let mut millis = ((days * 86_400) + hour * 3_600 + minute * 60 + second) * 1_000;
    let mut rest = &timestamp[19..];
    if rest.starts_with('.') {
        let fraction_end = rest[1..]
            .find(|c: char| !c.is_ascii_digit())
            .map_or(rest.len(), |idx| idx + 1);
        let fraction = &rest[1..fraction_end];
        // Keep the first three digits verbatim, including short fractions.
        millis += fraction[..fraction.len().min(3)]
            .parse::<i64>()
            .unwrap_or(0);
        rest = &rest[fraction_end..];
    }
    if rest.starts_with(['+', '-']) {
        let (h, m) = parse_offset(&rest[1..])?;
        let offset = h * 3_600_000 + m * 60_000;
        if rest.starts_with('+') {
            millis -= offset;
        } else {
            millis += offset;
        }
    }
    Some(millis.max(0) as u64)
}

fn parse_offset(offset: &str) -> Option<(i64, i64)> {
    let offset = offset.trim_end_matches('Z').trim();
    if offset.is_empty() {
        return Some((0, 0));
    }
    let (h, m) = offset.split_once(':').unwrap_or((offset, "0"));
    Some((h.parse().ok()?, m.parse().ok()?))
}

/// Days from the Unix epoch for the civil dates in session and cron records.
pub(crate) fn civil_days(year: i64, month: i64, day: i64) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (y, mp) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Parse a session file body into entries; malformed lines are skipped.
#[must_use]
pub fn parse_session_entries(content: &str) -> Vec<FileEntry> {
    let mut entries: Vec<FileEntry> = content
        .trim()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    apply_child_usage_attributions(&mut entries);
    entries
}

async fn read_history(path: std::path::PathBuf) -> anyhow::Result<Vec<FileEntry>> {
    let entries = tokio::task::spawn_blocking(move || {
        std::fs::read_to_string(path).map(|text| parse_session_entries(&text))
    })
    .await??;
    Ok(entries)
}

/// Fold `child_usage_attributed` aggregates into their target assistant
/// messages so replayed sessions see the same usage the live turn did.
fn apply_child_usage_attributions(entries: &mut [FileEntry]) {
    // Attributions are cumulative, not additive. The last aggregate wins,
    // even if its assistant appears later in the file. With duplicate ids
    // only the last assistant is the target.
    let mut aggregates = HashMap::new();
    for entry in &*entries {
        if let FileEntry::ChildUsageAttributed { payload, .. } = entry {
            aggregates.insert(payload.target_id.clone(), payload.aggregate_usage);
        }
    }
    for entry in entries.iter_mut().rev() {
        if let FileEntry::Message {
            base: EntryBase { id: Some(id), .. },
            message: AgentMessage::Assistant(assistant),
        } = entry
        {
            if let Some(usage) = aggregates.remove(id) {
                assistant.usage = usage;
            }
        }
    }
}

fn generate_id(taken: impl Fn(&str) -> bool) -> String {
    (0..100)
        .find_map(|_| {
            let mut id = uuid::Uuid::new_v4().simple().to_string();
            id.truncate(8);
            (!taken(&id)).then_some(id)
        })
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
}

/// v1 had no ids; threads are the whole file.
fn migrate_v1_to_v2(entries: &mut [FileEntry]) {
    let mut ids = std::collections::HashSet::new();
    let mut prev_id: Option<String> = None;
    let mut compaction_fixes: Vec<(usize, usize)> = Vec::new();
    for (position, entry) in entries.iter_mut().enumerate() {
        if let FileEntry::Header { header } = entry {
            header.version = Some(2);
            continue;
        }
        let id = generate_id(|id| ids.contains(id));
        ids.insert(id.clone());
        if let Some(base) = entry_base_mut(entry) {
            base.id = Some(id.clone());
            base.parent_id.clone_from(&prev_id);
        }
        prev_id = Some(id);
        // Compaction firstKeptEntryIndex references an earlier entry whose id
        // this pass just assigned; resolve after the loop.
        if let FileEntry::Compaction { payload, .. } = entry {
            if let Some(index) = payload
                .details
                .as_ref()
                .and_then(|details| details.get("firstKeptEntryIndex"))
                .and_then(serde_json::Value::as_u64)
            {
                compaction_fixes.push((position, index as usize));
            }
        }
    }
    for (compaction_position, target_index) in compaction_fixes {
        let Some(target_id) = entries
            .get(target_index)
            .and_then(|entry| entry.id())
            .map(str::to_string)
        else {
            continue;
        };
        if let FileEntry::Compaction { payload, .. } = &mut entries[compaction_position] {
            payload.first_kept_entry_id = target_id;
        }
    }
}

fn entry_base_mut(entry: &mut FileEntry) -> Option<&mut EntryBase> {
    match entry {
        FileEntry::Header { .. } | FileEntry::Unknown { .. } => None,
        FileEntry::Message { base, .. }
        | FileEntry::ThinkingLevelChange { base, .. }
        | FileEntry::ServiceTierChange { base, .. }
        | FileEntry::ModelChange { base, .. }
        | FileEntry::Compaction { base, .. }
        | FileEntry::BranchSummary { base, .. }
        | FileEntry::Custom { base, .. }
        | FileEntry::ChildUsageAttributed { base, .. }
        | FileEntry::Label { base, .. }
        | FileEntry::SessionInfo { base, .. }
        | FileEntry::SessionState { base, .. }
        | FileEntry::GitState { base, .. }
        | FileEntry::CustomMessage { base, .. } => Some(base),
    }
}

fn first_header(entries: &[FileEntry]) -> Option<&eukhe_types::session::SessionHeader> {
    entries.iter().find_map(|entry| match entry {
        FileEntry::Header { header } => Some(header),
        _ => None,
    })
}

/// Migrate entries to the current version; true when a rewrite happened.
pub fn migrate_to_current_version(entries: &mut [FileEntry]) -> bool {
    let version = first_header(entries)
        .and_then(|header| header.version)
        .unwrap_or(1);
    if version >= CURRENT_SESSION_VERSION {
        return false;
    }
    if version < 2 {
        migrate_v1_to_v2(entries);
    }
    // The v3 hookMessage-to-custom rewrite happens upstream. Only the
    // headers change here, including any subsequent headers in the file.
    for entry in entries {
        if let FileEntry::Header { header } = entry {
            header.version = Some(CURRENT_SESSION_VERSION);
        }
    }
    true
}

/// Reconstructed conversation state at a leaf.
pub struct SessionContext {
    pub messages: Vec<AgentMessage>,
    pub thinking_level: String,
    pub service_tier: Option<eukhe_types::ai::ServiceTier>,
    pub model: Option<(String, String)>,
}

impl SessionContext {
    /// Settings are last-write-wins on a forward walk, including live appends.
    fn apply_settings(&mut self, entry: &FileEntry) {
        match entry {
            FileEntry::ThinkingLevelChange { payload, .. } => {
                self.thinking_level.clone_from(&payload.thinking_level);
            }
            FileEntry::ServiceTierChange { payload, .. } => {
                self.service_tier = payload.service_tier;
            }
            FileEntry::ModelChange { payload, .. } => {
                self.model = Some((payload.provider.clone(), payload.model_id.clone()));
            }
            FileEntry::Message {
                message: AgentMessage::Assistant(assistant),
                ..
            } => {
                self.model = Some((
                    assistant.provider.clone(),
                    assistant.model.as_ref().to_owned(),
                ));
            }
            _ => {}
        }
    }
}

fn non_bootstrap(entry: &FileEntry) -> bool {
    !matches!(
        entry,
        FileEntry::Header { .. }
            | FileEntry::ModelChange { .. }
            | FileEntry::ThinkingLevelChange { .. }
            | FileEntry::ServiceTierChange { .. }
    )
}

/// Newest first; stop on a missing parent or a corrupt parent cycle.
fn ancestors<'a>(
    entries: &'a [FileEntry],
    leaf: Option<usize>,
    lookup: impl Fn(&str) -> Option<usize> + 'a,
) -> impl Iterator<Item = usize> + 'a {
    let mut visited = std::collections::HashSet::new();
    std::iter::successors(leaf, move |&index| {
        entries[index].parent_id().and_then(&lookup)
    })
    .take_while(move |&index| visited.insert(index))
}

/// Walk the parent chain from the leaf, reconstructing the model context
/// (summary-first when a compaction is on the path).
#[must_use]
pub fn build_session_context(entries: &[FileEntry], leaf_id: Option<&str>) -> SessionContext {
    context_for(entries, leaf_id, None)
}

fn context_for(
    entries: &[FileEntry],
    leaf_id: Option<&str>,
    window: Option<&window::WindowedSessionStore>,
) -> SessionContext {
    let by_id: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| entry.id().map(|id| (id, index)))
        .collect();

    let leaf_index: Option<usize> = match leaf_id {
        Some("") | None => entries.len().checked_sub(1),
        Some(id) => by_id.get(id).copied(),
    };
    let mut path: Vec<_> = ancestors(entries, leaf_index, |id| by_id.get(id).copied()).collect();
    path.reverse();

    let mut context = empty_context();
    if let Some(settings) = window
        .filter(|w| !w.full_history())
        .map(window::WindowedSessionStore::settings)
    {
        context.thinking_level.clone_from(&settings.thinking_level);
        context.service_tier = settings.service_tier;
        context.model.clone_from(&settings.model);
    } else {
        for &index in &path {
            context.apply_settings(&entries[index]);
        }
    }
    context.messages = project_messages(entries, &path);
    context
}

fn project_messages(entries: &[FileEntry], path: &[usize]) -> Vec<AgentMessage> {
    let message = |&index: &usize| {
        let entry = &entries[index];
        match entry {
            FileEntry::Message { message, .. } => Some(message.clone()),
            FileEntry::CustomMessage { payload, .. } => {
                Some(AgentMessage::Custom(create_custom_message(payload, entry)))
            }
            FileEntry::BranchSummary { payload, .. } if !payload.summary.is_empty() => Some(
                AgentMessage::BranchSummary(eukhe_types::session::BranchSummaryMessage {
                    summary: payload.summary.clone(),
                    from_id: payload.from_id.clone(),
                    timestamp: timestamp_to_millis(entry.timestamp()),
                }),
            ),
            _ => None,
        }
    };

    let compaction = path.iter().rev().find_map(|&index| {
        if let FileEntry::Compaction { payload, .. } = &entries[index] {
            Some((index, payload))
        } else {
            None
        }
    });
    let mut messages = Vec::new();
    let mut tail = path;
    if let Some((index, payload)) = compaction {
        let prefix = &path[..path.partition_point(|&i| i < index)];
        let retained: Vec<_> = prefix
            .iter()
            .skip_while(|&&i| entries[i].id().unwrap_or_default() != payload.first_kept_entry_id)
            .filter_map(message)
            .collect();
        messages.push(AgentMessage::CompactionSummary(CompactionSummaryMessage {
            summary: payload.summary.clone(),
            tokens_before: payload.tokens_before,
            retained_message_count: Some(retained.len() as u64),
            custom_instructions: payload.custom_instructions.clone(),
            timestamp: timestamp_to_millis(entries[index].timestamp()),
        }));
        messages.extend(retained);
        tail = &path[path.partition_point(|&i| i <= index)..];
    }
    messages.extend(tail.iter().filter_map(message));
    messages
}

pub(crate) fn create_custom_message(
    payload: &CustomMessageEntry,
    entry: &FileEntry,
) -> CustomMessage {
    CustomMessage {
        custom_type: payload.custom_type.clone(),
        content: payload.content.clone(),
        display: payload.display,
        details: payload.details.clone(),
        timestamp: timestamp_to_millis(entry.timestamp()),
        rest: JsonMap::new(),
    }
}

fn empty_context() -> SessionContext {
    SessionContext {
        messages: Vec::new(),
        thinking_level: "off".to_string(),
        service_tier: None,
        model: None,
    }
}

#[cfg(test)]
mod context_tests {
    use super::build_session_context;
    use super::parse_session_entries;
    use eukhe_types::session::AgentMessage;

    fn assistant_json(id: &str, parent: &str, model: &str, usage_in: u64) -> String {
        serde_json::json!({
            "type": "message",
            "id": id,
            "parentId": if parent == "null" { serde_json::Value::Null } else { serde_json::json!(parent) },
            "timestamp": "2024-01-01T00:00:00.000Z",
            "message": {
                "role": "assistant",
                "content": [],
                "api": "anthropic-messages",
                "provider": "anthropic",
                "model": model,
                "usage": {
                    "input": usage_in,
                    "output": 1,
                    "cacheRead": 0,
                    "cacheWrite": 0,
                    "totalTokens": usage_in,
                    "cost": { "input": usage_in, "output": 1, "cacheRead": 0, "cacheWrite": 0, "total": usage_in }
                },
                "stopReason": "stop",
                "timestamp": 0
            }
        })
        .to_string()
    }

    #[test]
    fn context_walks_parent_chain() {
        let content = format!(
            r#"
{{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}}
{{"type":"message","id":"u1","parentId":null,"timestamp":"2024-01-01T00:00:01.000Z","message":{{"role":"user","content":[{{"type":"text","text":"hi"}}],"timestamp":0}}}}
{assistant_json}
{{"type":"thinking_level_change","id":"t1","parentId":"a1","timestamp":"2024-01-01T00:00:03.000Z","thinkingLevel":"high"}}
{{"type":"model_change","id":"m1","parentId":"t1","timestamp":"2024-01-01T00:00:04.000Z","provider":"openai","modelId":"gpt-x"}}
"#,
            assistant_json = assistant_json("a1", "u1", "claude-x", 10),
        );
        let entries = parse_session_entries(&content);
        let session_context = build_session_context(&entries, None);
        assert_eq!(session_context.thinking_level, "high");
        assert_eq!(
            session_context.model,
            Some(("openai".to_string(), "gpt-x".to_string()))
        );
        assert_eq!(session_context.messages.len(), 2);
        assert!(matches!(session_context.messages[0], AgentMessage::User(_)));
        assert!(matches!(
            session_context.messages[1],
            AgentMessage::Assistant(_)
        ));
    }

    #[test]
    fn compaction_rebuilds_summary_first() {
        let content = String::from(
            r#"
{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}
{"type":"message","id":"u1","parentId":null,"timestamp":"2024-01-01T00:00:01.000Z","message":{"role":"user","content":"old","timestamp":0}}
{"type":"message","id":"u2","parentId":"u1","timestamp":"2024-01-01T00:00:02.000Z","message":{"role":"user","content":"kept","timestamp":0}}
{"type":"compaction","id":"c1","parentId":"u2","timestamp":"2024-01-01T00:00:03.000Z","summary":"the story so far","firstKeptEntryId":"u2","tokensBefore":1234}
{"type":"message","id":"u3","parentId":"c1","timestamp":"2024-01-01T00:00:04.000Z","message":{"role":"user","content":"after","timestamp":0}}
"#,
        );
        let entries = parse_session_entries(&content);
        let session_context = build_session_context(&entries, None);
        // Summary message, then kept message, then post-compaction message.
        assert_eq!(session_context.messages.len(), 3);
        match &session_context.messages[0] {
            AgentMessage::CompactionSummary(summary) => {
                assert_eq!(summary.summary, "the story so far");
                assert_eq!(summary.tokens_before, 1234);
                assert_eq!(summary.retained_message_count, Some(1));
            }
            _ => panic!("expected compaction summary first"),
        }
        match &session_context.messages[2] {
            AgentMessage::User(user) => {
                assert_eq!(user.content.text(), "after");
            }
            _ => panic!("expected final user message"),
        }
        // The retained pre-compaction message follows the summary.
        match &session_context.messages[1] {
            AgentMessage::User(user) => assert_eq!(user.content.text(), "kept"),
            _ => panic!("expected retained user message"),
        }
    }

    #[test]
    fn child_usage_attribution_folds_into_assistant() {
        let content = format!(
            r#"
{{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}}
{assistant}
{{"type":"child_usage_attributed","id":"c1","parentId":"a1","timestamp":"2024-01-01T00:00:02.000Z","targetId":"a1","origin":"spawn_task","childUsage":{{"input":50,"output":5,"cacheRead":0,"cacheWrite":0,"totalTokens":55,"cost":{{"input":50,"output":5,"cacheRead":0,"cacheWrite":0,"total":55}}}},"aggregateUsage":{{"input":100,"output":10,"cacheRead":0,"cacheWrite":0,"totalTokens":110,"cost":{{"input":100,"output":10,"cacheRead":0,"cacheWrite":0,"total":110}}}}}}
"#,
            assistant = assistant_json("a1", "null", "m", 10),
        );
        let entries = parse_session_entries(&content);
        // The folded usage replaces the stored one on replay.
        if let Some(eukhe_types::session::FileEntry::Message {
            message: AgentMessage::Assistant(assistant),
            ..
        }) = entries.iter().find(|entry| entry.id() == Some("a1"))
        {
            assert_eq!(assistant.usage.input, 100);
        } else {
            panic!("assistant entry missing");
        }
    }
}
