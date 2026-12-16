//! The id + timestamp mint (moved with its concern): the session id
//! minters, the session file path, and the ISO-8601 timestamps.

use super::{Path, PathBuf};

/// `UUIDv7` (timestamp-ordered, like the TS `createSessionId`).
pub(super) fn create_session_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[must_use]
pub fn get_session_file_path(session_dir: &Path, session_id: &str) -> PathBuf {
    session_dir.join(format!("{session_id}.jsonl"))
}

#[must_use]
pub fn format_iso_now() -> String {
    // ISO-8601 with millisecond precision, like `new Date().toISOString()`.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let millis = now.as_millis();
    format_iso(millis as i64)
}

/// Format unix milliseconds as an ISO-8601 UTC timestamp.
#[must_use]
pub fn format_iso(millis: i64) -> String {
    let days = millis.div_euclid(86_400_000);
    let time_ms = millis.rem_euclid(86_400_000);
    let (year, month, day) = eukhe_types::calendar::civil_from_days(days);
    let hour = time_ms / 3_600_000;
    let minute = (time_ms / 60_000) % 60;
    let second = (time_ms / 1_000) % 60;
    let ms = time_ms % 1_000;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}
