//! Output rendering for the discovery commands: the daemon table (TS
//! `cli/daemon-ps-format.ts`) and the chalk-colored action lines of
//! `daemon-ps.ts`. Colors follow chalk's auto-detection: styled output only
//! when stdout is a terminal and `NO_COLOR` is unset. Piped output (the
//! differential corpus) is plain.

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
    let table = crate::daemon_session_list::format_table(&headers, &rows);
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
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 7 {
        return format!("{days}d");
    }
    format!("{}w", days / 7)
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
mod tests {
    use super::*;

    fn daemon(socket: &str, status: DaemonStatus, is_default: bool) -> DaemonInfo {
        DaemonInfo {
            socket_path: std::path::PathBuf::from(socket),
            pid: Some(42),
            uptime_seconds: Some(3_700),
            version: Some("0.1.0".to_string()),
            protocol_version: Some(7),
            schema_id: Some("schema".to_string()),
            build_id: None,
            executable_path: None,
            pid_source: Some(super::super::PidSource::Listener),
            session_count: Some(2),
            status,
            is_default,
            has_tracked_workers: None,
        }
    }

    #[test]
    fn table_matches_the_ts_layout() {
        let table = format_daemon_list_table(
            &[
                daemon("/tmp/eukhe-1000/daemon.sock", DaemonStatus::Current, true),
                daemon("/tmp/other.sock", DaemonStatus::Stale, false),
            ],
            Styling::Plain,
        );
        // Column widths: socket 29 (the starred default path), pid 3,
        // version 7, status 7, sessions 8, uptime 6; two-space gutters.
        let expected_header = [
            ("socket", 29),
            ("pid", 3),
            ("version", 7),
            ("status", 7),
            ("sessions", 8),
            ("uptime", 6),
        ]
        .iter()
        .map(|(header, width)| format!("{header}{}", " ".repeat(width - header.len())))
        .collect::<Vec<_>>()
        .join("  ");
        let mut lines = table.split('\n');
        assert_eq!(lines.next().unwrap(), expected_header);
        assert!(lines
            .next()
            .unwrap()
            .starts_with("/tmp/eukhe-1000/daemon.sock *  42   0.1.0"));
        // The footnote names the default service.
        assert!(table.ends_with("* default background service"));
    }

    #[test]
    fn uptime_matches_the_ts_buckets() {
        assert_eq!(format_uptime(None), "");
        assert_eq!(format_uptime(Some(59)), "59s");
        assert_eq!(format_uptime(Some(60)), "1m");
        assert_eq!(format_uptime(Some(3_700)), "1h");
        assert_eq!(format_uptime(Some(90_000)), "1d");
        assert_eq!(format_uptime(Some(700_000)), "1w");
    }
}
