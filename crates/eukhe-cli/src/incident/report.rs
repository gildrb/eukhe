//! The incident timeline report (TS `buildIncidentReport` and its
//! aggregation/rendering helpers).

use eukhe_bend::rules::shape::INCIDENT_RULES;
use eukhe_types::incident::{
    collect_incident_events, collect_worker_pid_map, compute_incident_anomalies,
    format_incident_duration, IncidentCategory, IncidentEvent, IncidentLogEntry, IncidentSeverity,
};
use std::collections::HashMap;

use super::time::format_incident_time;
use crate::styling::{Sgr, Styling};

/// The resolved window and filters of one report (TS
/// `IncidentReportOptions`).
#[derive(Debug, Clone, Default)]
pub(crate) struct IncidentReportOptions {
    pub(crate) since_ms: i64,
    pub(crate) until_ms: i64,
    pub(crate) session: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) scanned_count: Option<usize>,
    pub(crate) skipped_count: Option<usize>,
    pub(crate) styling: Styling,
}

/// One rendered report (TS `IncidentReport`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IncidentReport {
    pub(crate) text: String,
}

/// TS `colorizeSeverity` rides chalk (auto-disabled off-TTY and under
/// `NO_COLOR`); the palette matches the TS: red for critical/error,
/// yellow for warn, dim for info.
fn colorize_severity(styling: Styling, severity: IncidentSeverity, label: &str) -> String {
    let code = match severity {
        IncidentSeverity::Critical | IncidentSeverity::Error => Sgr::Red,
        IncidentSeverity::Warn => Sgr::Yellow,
        IncidentSeverity::Info => Sgr::Dim,
    };
    styling.paint(code, label)
}

/// One aggregated timeline row: identical events collapse to a count with
/// their first and last timestamps (TS `AggregatedEvent`).
struct AggregatedEvent<'a> {
    first: &'a IncidentEvent,
    last_ms: i64,
    count: usize,
    /// The section-arrival index, breaking exact first-time ties the way
    /// the TS `Map` insertion order does.
    arrival: usize,
}

/// Group identical events (`category|subject|summary`), keeping the first
/// and last time and the repeat count, ordered by first timestamp (TS
/// `aggregateIncidentEvents`; the arrival order breaks exact-time ties
/// the way the TS `Map` insertion order does).
fn aggregate_incident_events<'a>(
    events: impl Iterator<Item = &'a IncidentEvent>,
) -> Vec<AggregatedEvent<'a>> {
    let mut groups = HashMap::new();
    for (arrival, incident) in events.enumerate() {
        // A section already fixes the category.
        let key = format!("{}|{}", incident.subject, incident.summary);
        let group = groups.entry(key).or_insert(AggregatedEvent {
            first: incident,
            last_ms: incident.time_ms,
            count: 0,
            arrival,
        });
        group.count += 1;
        group.last_ms = group.last_ms.max(incident.time_ms);
        if incident.time_ms < group.first.time_ms {
            group.first = incident;
        }
    }
    let mut aggregated: Vec<_> = groups.into_values().collect();
    aggregated.sort_by_key(|group| (group.first.time_ms, group.arrival));
    aggregated
}

/// True when the event names the session filter: session ids, worker ids,
/// and quoted session names prefix-match in both directions (TS
/// `sessionMatches`). An empty token (a missing session name) is a prefix
/// of every value and must not match every session filter.
fn session_matches(incident: &IncidentEvent, session: &str) -> bool {
    incident.tokens.iter().any(|token| {
        !token.is_empty() && (token.starts_with(session) || session.starts_with(token))
    })
}

/// Build the full incident timeline text for a window: classified events
/// are grouped into Supervisor events / Session anomalies / Recovery
/// sections, repeated identical events are aggregated with counts, and
/// per-subject stalls, error bursts, and event gaps are surfaced as
/// anomalies (TS `buildIncidentReport`).
pub(crate) fn build_incident_report(
    entries: &[IncidentLogEntry],
    options: &IncidentReportOptions,
) -> IncidentReport {
    let worker_pids = collect_worker_pid_map(INCIDENT_RULES, entries);
    let mut events = collect_incident_events(INCIDENT_RULES, entries, &worker_pids);
    let window = options.since_ms..=options.until_ms;
    events.retain(|incident| window.contains(&incident.time_ms));
    let in_window = events.len();
    if let Some(session) = options.session.as_deref() {
        events.retain(|incident| session_matches(incident, session));
        if events.is_empty() && in_window != 0 {
            return IncidentReport {
                text: format!(
                    "No daemon events between {} and {} UTC reference session \"{session}\".",
                    format_incident_time(options.since_ms),
                    format_incident_time(options.until_ms)
                ),
            };
        }
    }
    // Keep each section's order; only non-anomalies feed the detector.
    let logged_anomalies: Vec<_> = events
        .extract_if(.., |incident| {
            incident.category == IncidentCategory::Anomaly
        })
        .collect();
    let anomalies = compute_incident_anomalies(&events);
    events.extend(logged_anomalies);
    events.extend(anomalies);

    let mut header = vec!["Eukhe incident timeline".to_string()];
    header.push(format!(
        "Window: {} -> {} UTC ({})",
        format_incident_time(options.since_ms),
        format_incident_time(options.until_ms),
        format_incident_duration(options.until_ms - options.since_ms)
    ));
    if let Some(source) = options.source.as_deref() {
        let skipped = options.skipped_count.unwrap_or(0);
        let skipped_text = if skipped > 0 {
            format!(", {skipped} unreadable skipped")
        } else {
            String::new()
        };
        header.push(format!(
            "Source: {source} ({} lines scanned, {in_window} events in window{skipped_text})",
            options.scanned_count.unwrap_or(entries.len())
        ));
    }
    if let Some(session) = &options.session {
        header.push(format!("Session filter: {session}"));
    }

    // `[...header, "", ...sections.flatMap(section => [section.title,
    // ...section.lines, ""])]` joined and trimmed.
    let mut lines = header;
    for (title, category) in [
        ("Supervisor events", IncidentCategory::Supervisor),
        ("Session anomalies", IncidentCategory::Anomaly),
        ("Recovery", IncidentCategory::Recovery),
    ] {
        lines.push(String::new());
        lines.push(title.to_string());
        let section_events = events
            .iter()
            .filter(|incident| incident.category == category);
        let groups = aggregate_incident_events(section_events);
        if groups.is_empty() {
            lines.push(format!("  {}", options.styling.paint(Sgr::Dim, "(none)")));
        }
        lines.extend(groups.into_iter().map(|group| {
            let suffix = if group.count > 1 {
                format!(
                    " (x{}, until {})",
                    group.count,
                    format_incident_time(group.last_ms)
                )
            } else {
                String::new()
            };
            format!(
                "  {}  {}  {}{}",
                format_incident_time(group.first.time_ms),
                colorize_severity(
                    options.styling,
                    group.first.severity,
                    &format!("{:<8}", group.first.severity)
                ),
                group.first.summary,
                suffix
            )
        }));
    }
    let text = lines.join("\n").trim_end().to_string();
    IncidentReport { text }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
