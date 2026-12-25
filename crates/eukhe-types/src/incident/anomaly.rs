use super::{
  burst_classes, EventClass, IncidentCategory, IncidentEvent, IncidentSeverity,
  ERROR_BURST_THRESHOLD, ERROR_BURST_WINDOW_MS, STALL_GAP_MS, TIMEOUT_STALL_WINDOW_MS,
};
use std::collections::HashMap;

/// Compact duration for spans and gaps (TS `formatIncidentDuration`):
/// seconds, then minutes+seconds, then hours+minutes.
#[must_use]
pub fn format_incident_duration(ms: i64) -> String {
  // `Math.round(ms / 1000)` with at least one second (a zero-span gap
  // still reads as 1s, never 0s).
  let total_seconds = ((ms + 500) / 1000).max(1);
  let seconds = total_seconds % 60;
  let minutes = (total_seconds / 60) % 60;
  let hours = total_seconds / 3600;
  if hours > 0 {
    let minute_part = if minutes > 0 {
      format!("{minutes}m")
    } else {
      String::new()
    };
    format!("{hours}h{minute_part}")
  } else if minutes > 0 {
    let second_part = if seconds > 0 {
      format!("{seconds}s")
    } else {
      String::new()
    };
    format!("{minutes}m{second_part}")
  } else {
    format!("{seconds}s")
  }
}

/// The highest severity among the events (TS `maxSeverity`).
fn max_severity(events: &[&IncidentEvent]) -> IncidentSeverity {
  events
    .iter()
    .map(|event| event.severity)
    .max_by_key(|severity| severity.rank())
    .unwrap_or(IncidentSeverity::Info)
}

/// The densest run of time-sorted events within `window_ms` of each other,
/// returned as the run's start index and length (TS `densestWindowRun`).
/// Shared by the stall and burst scans: only events close together form
/// one incident, so isolated events far apart never merge, whatever the
/// report window is.
fn densest_window_run(items: &[&IncidentEvent], window_ms: i64) -> (usize, usize) {
  let mut best_start = 0;
  let mut best_count = 0;
  let mut start = 0;
  for end in 0..items.len() {
    while items[end].time_ms - items[start].time_ms > window_ms {
      start += 1;
    }
    let count = end - start + 1;
    if count > best_count {
      best_count = count;
      best_start = start;
    }
  }
  (best_start, best_count)
}

/// Compute stall, error-burst, and event-gap anomaly lines from classified
/// events (TS `computeIncidentAnomalies`).
#[must_use]
pub fn compute_incident_anomalies(events: &[IncidentEvent]) -> Vec<IncidentEvent> {
  // Grouped in insertion order, like the TS `Map` iteration the
  // anomalies are pushed under.
  let by_subject = group_by_subject(
    events
      .iter()
      .filter(|incident| incident.category != IncidentCategory::Anomaly),
  );

  let mut anomalies: Vec<IncidentEvent> = Vec::new();
  for (subject, mut group) in by_subject {
    group.sort_by_key(|incident| incident.time_ms);
    let timeouts: Vec<&IncidentEvent> = group
      .iter()
      .copied()
      .filter(|incident| incident.event_class == EventClass::Timeout)
      .collect();
    if timeouts.len() >= 2 {
      let (start, count) = densest_window_run(&timeouts, TIMEOUT_STALL_WINDOW_MS);
      if count >= 2 {
        let cluster = &timeouts[start..start + count];
        let span = cluster[cluster.len() - 1].time_ms - cluster[0].time_ms;
        anomalies.push(anomaly(
          cluster[0].time_ms,
          IncidentSeverity::Error,
          subject,
          format!(
            "{subject}: {} command timeouts over {}",
            cluster.len(),
            format_incident_duration(span)
          ),
        ));
      }
    }
    let burst: Vec<&IncidentEvent> = group
      .iter()
      .copied()
      .filter(|incident| burst_classes().contains(&incident.event_class))
      .collect();
    if burst.len() >= ERROR_BURST_THRESHOLD {
      let (start, count) = densest_window_run(&burst, ERROR_BURST_WINDOW_MS);
      if count >= ERROR_BURST_THRESHOLD {
        let cluster = &burst[start..start + count];
        let span = cluster[cluster.len() - 1].time_ms - cluster[0].time_ms;
        anomalies.push(anomaly(
          cluster[0].time_ms,
          max_severity(cluster),
          subject,
          format!(
            "{subject}: {} warnings/errors over {}",
            cluster.len(),
            format_incident_duration(span)
          ),
        ));
      }
    }
    if subject.starts_with("session ") {
      for window in group.windows(2) {
        let gap = window[1].time_ms - window[0].time_ms;
        if gap >= STALL_GAP_MS {
          anomalies.push(anomaly(
            window[0].time_ms,
            IncidentSeverity::Warn,
            subject,
            format!(
              "{subject}: {} event gap (no logged events)",
              format_incident_duration(gap)
            ),
          ));
        }
      }
    }
  }
  anomalies.sort_by_key(|anomaly| anomaly.time_ms);
  anomalies
}

/// `events` grouped by subject, in first-seen order, like the TS `Map`
/// iteration the callers run under.
fn group_by_subject<'a>(
  events: impl Iterator<Item = &'a IncidentEvent>,
) -> Vec<(&'a str, Vec<&'a IncidentEvent>)> {
  let mut groups: Vec<(&str, Vec<&IncidentEvent>)> = Vec::new();
  for incident in events {
    if let Some((_, group)) = groups
      .iter_mut()
      .find(|(subject, _)| *subject == incident.subject)
    {
      group.push(incident);
    } else {
      groups.push((&incident.subject, vec![incident]));
    }
  }
  groups
}

/// One synthesized anomaly line (TS `computeIncidentAnomalies`' local
/// `push`).
fn anomaly(
  time_ms: i64,
  severity: IncidentSeverity,
  subject: &str,
  summary: String,
) -> IncidentEvent {
  IncidentEvent {
    time_ms,
    severity,
    category: IncidentCategory::Anomaly,
    event_class: EventClass::Anomaly,
    subject: subject.to_string(),
    summary,
    tokens: Vec::new(),
  }
}

/// Per subject, the latest timeout of the stall cluster
/// [`compute_incident_anomalies`] reports — the densest run within
/// `TIMEOUT_STALL_WINDOW_MS` (TS `latestIncidentStallTimeoutBySubject`).
/// The agents-view notice anchors its dismissal horizon there, so the
/// notice, its horizon, and the reported cluster always describe the same
/// incident, even when the window holds several stalls on one subject.
#[must_use]
pub fn latest_incident_stall_timeout_by_subject(events: &[IncidentEvent]) -> HashMap<String, i64> {
  // Grouped in insertion order, like the TS `Map` iteration below.
  let timeouts_by_subject = group_by_subject(
    events
      .iter()
      .filter(|incident| incident.event_class == EventClass::Timeout),
  );
  let mut latest_by_subject = HashMap::new();
  for (subject, mut timeouts) in timeouts_by_subject {
    timeouts.sort_by_key(|incident| incident.time_ms);
    let (start, count) = densest_window_run(&timeouts, TIMEOUT_STALL_WINDOW_MS);
    if count >= 2 {
      latest_by_subject.insert(subject.to_owned(), timeouts[start + count - 1].time_ms);
    }
  }
  latest_by_subject
}

#[cfg(test)]
#[path = "anomaly_tests.rs"]
mod tests;
