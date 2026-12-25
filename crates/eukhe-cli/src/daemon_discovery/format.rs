use super::{DaemonInfo, DaemonStatus};
use crate::styling::{Sgr, Styling};

/// One status determines both its wire label and severity color.
fn color_status(styling: Styling, status: DaemonStatus) -> String {
  let (label, color) = match status {
    DaemonStatus::Current => ("current", Sgr::Green),
    DaemonStatus::Stale => ("stale", Sgr::Yellow),
    DaemonStatus::Unreachable => ("unreachable", Sgr::Red),
    DaemonStatus::OrphanFile => ("orphan-file", Sgr::Dim),
  };
  styling.paint(color, label)
}

/// The discovered-daemon table (TS `formatDaemonListTable`): socket, pid,
/// version, status, sessions, uptime; the default socket is starred with a
/// footnote. Piped stdout gets the same padded layout.
pub(crate) fn format_daemon_list_table(daemons: &[DaemonInfo], styling: Styling) -> String {
  let headers = ["socket", "pid", "version", "status", "sessions", "uptime"];
  let rows: Vec<[String; 6]> = daemons
    .iter()
    .map(|daemon| {
      [
        if daemon.is_default {
          format!("{} *", daemon.socket_path.display())
        } else {
          daemon.socket_path.display().to_string()
        },
        daemon.pid.map_or_default(|pid| pid.to_string()),
        daemon.version.clone().unwrap_or_default(),
        color_status(styling, daemon.status),
        daemon
          .session_count
          .map_or_default(|count| count.to_string()),
        format_uptime(daemon.uptime_seconds),
      ]
    })
    .collect();
  let table = crate::table::format_table(&headers, &rows);
  if daemons.iter().any(|daemon| daemon.is_default) {
    format!(
      "{table}\n\n{}",
      styling.paint(Sgr::Dim, "* default background service")
    )
  } else {
    table
  }
}

/// Compact uptime (TS `formatUptime`): seconds, minutes, hours, days, weeks.
pub(crate) fn format_uptime(uptime_seconds: Option<u64>) -> String {
  let Some(seconds) = uptime_seconds else {
    return String::new();
  };
  crate::util_time::duration_unit(seconds, &[(60, "m"), (60, "h"), (24, "d"), (7, "w")])
}

/// Print successes first, then the services kept or failed. The labels
/// include the padding that aligns the two groups (TS `daemon-ps.ts`).
pub(super) fn print_report(
  actions: &[(String, String)],
  reasons: &[(String, String)],
  success: &str,
  failure: &str,
  failure_color: Sgr,
) {
  if actions.is_empty() && reasons.is_empty() {
    println!("No background services.");
    return;
  }
  let styling = Styling::for_stdout();
  for (rows, label, color) in [
    (actions, success, Sgr::Green),
    (reasons, failure, failure_color),
  ] {
    for (socket_path, detail) in rows {
      println!(
        "{}",
        styling.paint(color, &format!("{label} {socket_path}: {detail}"))
      );
    }
  }
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
