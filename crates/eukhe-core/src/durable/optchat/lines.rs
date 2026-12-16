//! What one committed entry adds to the chat log (spec §1, §6), and what
//! each entry is to a call's request. The user's words, the agent's
//! replies and tool calls, and tool results are logged; reports and
//! background events that reach the model are logged as `work` messages
//! starting with one `[id] `; harness nudges (autonomous continuations, and
//! the removed goal's in old sessions: not the user's words) and harness
//! state the next turn
//! re-derives (kernel notices, bookkeeping rows, summaries) are not.
//! Thinking is never logged. A tool result is clipped to its head and
//! tail; any other text longer than [`crate::memory::CAP`] characters is
//! logged as several messages in a row, never cut. Images ride with their
//! message (its first piece), so `zoom(id, 1)` gives them back (§5).

use eukhe_chord::json::JsonValue;
use eukhe_durable::entries::{UserData, ASSISTANT_ENTRY, TOOL_RESULT_ENTRY, USER_ENTRY};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{EntryData, EntryRecord};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{
    AssistantContentBlock, ImageContent, Message, UserContent, UserContentBlock,
};

use crate::durable::entries::{
    is_input_entry, user_contents, CustomEntryData, BASH_ENTRY, CUSTOM_ENTRY,
};
use crate::memory::{cap_text, labeled, text_pieces, Kind};

/// One message for the chat log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogLine {
    pub kind: Kind,
    pub text: String,
    /// The images the message carried, `[image: mime]` in its text.
    pub images: Vec<ImageContent>,
}

/// What an entry's model messages are to the first message of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lead {
    /// Joins the user's texts in the call's first message: the user's
    /// words, reports, nudges, the user's `!` runs.
    Joins,
    /// Harness state or a summary: rides right after the call's first
    /// message.
    State,
}

/// How a leading entry of a call enters its first message.
pub(crate) fn lead_of(entry: &EntryRecord) -> Lead {
    if is_input_entry(entry) || entry.kind == BASH_ENTRY.kind() {
        return Lead::Joins;
    }
    if entry.kind == CUSTOM_ENTRY.kind() {
        return match classify_custom(entry) {
            CustomRow::Report(_) | CustomRow::Nudge => Lead::Joins,
            CustomRow::State => Lead::State,
        };
    }
    Lead::State
}

/// The chat log lines of committed entries, in order: a long text is
/// split over several lines of the same kind, the first carrying the
/// entry's images.
///
/// # Errors
///
/// A `pi.user` entry whose origin does not decode, or a report whose text
/// does not start with its header.
pub(crate) fn entry_lines(entries: &[EntryRecord]) -> SessionResult<Vec<LogLine>> {
    let mut lines = Vec::new();
    for entry in entries {
        for (kind, text, blocks) in whole_lines(entry)? {
            let mut images = blocks_images(blocks);
            lines.extend(text_pieces(&text).map(|piece| LogLine {
                kind,
                text: piece.to_owned(),
                images: std::mem::take(&mut images),
            }));
        }
    }
    Ok(lines)
}

/// Count the same pieces as the logger without copying the text or images into log lines.
pub(super) fn entry_line_count(entry: &EntryRecord) -> SessionResult<usize> {
    Ok(whole_lines(entry)?
        .iter()
        .map(|(_, text, _)| text_pieces(text).count())
        .sum())
}

/// A chat as `zoom("Name")` gives it: each of its entries' log lines as
/// `kind: text`, one after the other.
///
/// # Errors
///
/// As [`entry_lines`].
pub(crate) fn chat_text(entries: &[EntryRecord]) -> SessionResult<String> {
    let mut lines = Vec::new();
    for entry in entries {
        lines.extend(
            whole_lines(entry)?
                .into_iter()
                .map(|(kind, text, _)| labeled(kind, &text)),
        );
    }
    Ok(lines.join("\n"))
}

/// One message before long texts are split: kind, owned text, and borrowed image blocks.
type WholeLine<'a> = (Kind, String, &'a [UserContentBlock]);

/// The lines of one entry before long texts are split.
fn whole_lines(entry: &EntryRecord) -> SessionResult<Vec<WholeLine<'_>>> {
    if is_input_entry(entry) {
        return input_lines(entry);
    }
    let messages = entry.model.as_deref().unwrap_or_default();
    if entry.kind == ASSISTANT_ENTRY.kind() {
        return Ok(messages.iter().flat_map(assistant_lines).collect());
    }
    if entry.kind == TOOL_RESULT_ENTRY.kind() {
        return Ok(messages.iter().filter_map(tool_result_line).collect());
    }
    if entry.kind == CUSTOM_ENTRY.kind() {
        let CustomRow::Report(custom_type) = classify_custom(entry) else {
            return Ok(Vec::new());
        };
        let text = user_contents(entry)
            .map(user_text)
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        return Ok(vec![(
            Kind::Work,
            custom_report_line(entry, custom_type, &text),
            &[],
        )]);
    }
    if entry.kind == BASH_ENTRY.kind() {
        return Ok(bash_line(entry).into_iter().collect());
    }
    // `pi.system`, `pi.reset`, `pi.compaction`, branch and compaction
    // summaries, custom state: the harness's own rows and rewrites of
    // history already in the log.
    Ok(Vec::new())
}

/// Who produced a placed input: a `pi.user` entry's origin, or an input
/// entry's `data.origin` (the user's when absent, as `pi.user` reads).
fn input_origin(entry: &EntryRecord) -> SessionResult<InputOrigin> {
    if entry.kind == USER_ENTRY.kind() {
        return Ok(UserData::decode(entry.data.as_ref())?.origin);
    }
    let data = CustomEntryData::decode(entry.data.as_ref())?;
    Ok(data.origin.unwrap_or(InputOrigin::User))
}

/// A user input by its origin: the user's words with their images, or a
/// report normalized to its `[id] ` line; harness nudges are not logged.
fn input_lines(entry: &EntryRecord) -> SessionResult<Vec<WholeLine<'_>>> {
    let origin = input_origin(entry)?;
    let words = user_contents(entry)
        .map(|content| (content, user_text(content)))
        .filter(|(_, text)| !text.trim().is_empty());
    match origin {
        InputOrigin::User | InputOrigin::Loop { iteration: 1 } => Ok(words
            .map(|(content, text)| (Kind::User, text, user_content_blocks(content)))
            .collect()),
        // A repeat of the loop's prompt says nothing new; harness nudges
        // are not logged.
        InputOrigin::Loop { .. }
        | InputOrigin::Goal { .. }
        | InputOrigin::Autonomous { .. }
        | InputOrigin::Director
        | InputOrigin::QuotaResume
        | InputOrigin::CompactionResume
        | InputOrigin::RestartResume => Ok(Vec::new()),
        InputOrigin::Report { report } => words
            .map(|(_, text)| -> SessionResult<WholeLine<'_>> {
                let body = report.body(&text).map_err(SessionError::other)?;
                Ok((Kind::Work, report_line(&report, body), &[]))
            })
            .collect(),
    }
}

/// The talk accumulated so far, as one Eukhe entry when it is not blank.
fn flush_talk(entries: &mut Vec<WholeLine<'static>>, talk: &mut String) {
    if !talk.trim().is_empty() {
        entries.push((Kind::Eukhe, std::mem::take(talk), &[]));
    }
}

fn assistant_lines(message: &Message) -> Vec<WholeLine<'static>> {
    let Message::Assistant(assistant) = message else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut talk = String::new();
    for block in &assistant.content {
        match block {
            AssistantContentBlock::Text(text) => {
                if !talk.is_empty() && !text.text.is_empty() {
                    talk.push('\n');
                }
                talk.push_str(&text.text);
            }
            AssistantContentBlock::ToolCall(call) => {
                flush_talk(&mut entries, &mut talk);
                let arguments = serde_json::Value::Object(call.arguments.clone());
                entries.push((Kind::Tool, format!("{} {arguments}", call.name), &[]));
            }
            AssistantContentBlock::Thinking(_) => {}
        }
    }
    flush_talk(&mut entries, &mut talk);
    entries
}

/// A tool result, clipped, with the images it returned.
fn tool_result_line(message: &Message) -> Option<WholeLine<'_>> {
    let Message::ToolResult(result) = message else {
        return None;
    };
    Some((
        Kind::Echo,
        cap_text(&blocks_text(&result.content)),
        &result.content,
    ))
}

/// The user's own `!command`: what it ran and printed.
fn bash_line(entry: &EntryRecord) -> Option<WholeLine<'static>> {
    let data = entry.data.as_ref()?;
    if data.get("excludeFromContext").and_then(JsonValue::as_bool) == Some(true) {
        return None;
    }
    let field = |name: &str| data.get(name).and_then(JsonValue::as_str).unwrap_or("");
    let (command, output) = (field("command"), field("output"));
    Some((
        Kind::User,
        cap_text(&format!("Ran `{command}`\n{output}")),
        &[],
    ))
}

/// What a session `custom` row is to the chat.
enum CustomRow<'a> {
    /// A report or a background event: logged as `[id] ...` and delivered
    /// with the user's texts.
    Report(&'a str),
    /// A harness nudge (an old session's goal context): delivered with the user's
    /// texts, never logged (not the user's words).
    Nudge,
    /// Harness state and bookkeeping: re-derived every turn, or never
    /// model context; never logged, never among the user's texts.
    State,
}

fn classify_custom(entry: &EntryRecord) -> CustomRow<'_> {
    let custom_type = entry
        .data
        .as_ref()
        .and_then(|data| data.get("customType"))
        .and_then(JsonValue::as_str)
        .unwrap_or_default();
    match custom_type {
        "goal_context" | "autonomous_status" => CustomRow::Nudge,
        crate::durable::messages::HARNESS_DIGEST_CUSTOM_TYPE
        | "ipython_state"
        | "ipython_state_restored"
        | "python_skills_unavailable"
        | "thread_goal_state"
        | "refinement_notice"
        | "refinement_outcome"
        | "compaction_outcome"
        | "provider_retry_outcome"
        | "model_prompt_error"
        | crate::durable::rlm::kernel_unavailable_notice::KERNEL_UNAVAILABLE_CUSTOM_TYPE
        | "session_slash_command"
        | "session_slash_command_result"
        | "anthropic_subscription_warning_shown"
        | crate::agent_messaging::AGENT_REPLY_OWED_CUSTOM_TYPE
        | crate::durable::settings::SETTINGS_ERROR_CUSTOM_TYPE
        | eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE
        | eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE => CustomRow::State,
        custom_type => CustomRow::Report(custom_type),
    }
}

/// A report's log line: ONE leading `[id] `, then the headline and the
/// body (§6: "[Name] report"), so the compactor and the view tag it
/// `work`. The delivered input keeps its own header (`[agent-message from
/// child:x]\n\nbody` and the like); the log holds `[child:x] body`.
fn report_line(report: &Report, body: &str) -> String {
    let (id, headline) = match report {
        Report::AgentMessage { from, name } => (from.sender_label(name), String::new()),
        Report::ChildExited { child, exit } => (
            format!("child:{child}"),
            format!("exited ({})", exit.label()),
        ),
        Report::ChildStopped { child, left, items } => (
            format!("child:{child}"),
            format!("stopped ({left} of {items} items left)"),
        ),
        Report::ChildFailed {
            child,
            failure: Some(failure),
        } => (format!("child:{child}"), format!("failed ({failure})")),
        Report::ChildFailed {
            child,
            failure: None,
        } => (format!("child:{child}"), "failed".to_owned()),
        Report::Heartbeat { schedule, run } => {
            ("heartbeat".to_owned(), format!("{schedule} run#{run}"))
        }
        Report::BashDone {
            pid,
            exit_code,
            stopped_by: None,
        } => (
            "bash".to_owned(),
            format!("done pid:{pid} exit:{exit_code}"),
        ),
        Report::BashDone {
            pid,
            exit_code,
            stopped_by: Some(stopper),
        } => (
            "bash".to_owned(),
            format!("stopped by {} pid:{pid} exit:{exit_code}", stopper.label()),
        ),
        Report::JobSettled { job, status } => (
            format!("job:{job}"),
            format!("settled ({})", status.label()),
        ),
    };
    let mut line = format!("[{id}] {headline}");
    if !body.is_empty() {
        if !headline.is_empty() {
            line.push('\n');
        }
        line.push_str(body);
    }
    line
}

/// A custom report row's log line: an agent's answer as `[name] answer`
/// from its details, any other report as `[custom_type] text`.
fn custom_report_line(entry: &EntryRecord, custom_type: &str, text: &str) -> String {
    let reply = entry
        .data
        .as_ref()
        .filter(|_| custom_type == crate::agent_messaging::AGENT_REPLY_CUSTOM_TYPE)
        .and_then(|data| data.get("details"))
        .and_then(|details| {
            Some((
                details.get("from")?.as_str()?,
                details.get("message")?.as_str()?,
            ))
        });
    match reply {
        Some((from, message)) => format!(
            "[{}] {message}",
            crate::agent_messaging::sanitize_message_header_value(from)
        ),
        None => format!("[{custom_type}] {text}"),
    }
}

/// The text of user content: text blocks, images as `[image: mime]`, one
/// per line.
pub(crate) fn user_text(content: &UserContent) -> String {
    match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => blocks_text(blocks),
    }
}

/// The images of user content, in order (none for plain text).
pub(crate) fn user_images(content: &UserContent) -> Vec<ImageContent> {
    blocks_images(user_content_blocks(content))
}

fn user_content_blocks(content: &UserContent) -> &[UserContentBlock] {
    match content {
        UserContent::Text(_) => &[],
        UserContent::Blocks(blocks) => blocks,
    }
}

fn blocks_text(blocks: &[UserContentBlock]) -> String {
    blocks
        .iter()
        .map(|block| match block {
            UserContentBlock::Text(text) => text.text.to_string(),
            UserContentBlock::Image(image) => format!("[image: {}]", image.mime_type),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The image blocks among `blocks`, in order.
fn blocks_images(blocks: &[UserContentBlock]) -> Vec<ImageContent> {
    blocks
        .iter()
        .filter_map(|block| match block {
            UserContentBlock::Image(image) => Some(image.clone()),
            UserContentBlock::Text(_) => None,
        })
        .collect()
}
