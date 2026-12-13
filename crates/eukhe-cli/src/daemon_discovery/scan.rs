//! OS-level daemon discovery scans (TS `cli/daemon-ps.ts` scan half): the
//! listening-socket census (`ss` on Linux, `lsof` on macOS), the pid census,
//! and uptime enrichment. Parsing is pure and unit-tested against the exact
//! tool output shapes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{directory_entries, state_root_matches, DaemonStateRoot, DiscoveredDaemonProcess};

/// Linux comm names (and thus the process name `ss` reports) cap at 15 chars.
const MAX_COMM_LENGTH: usize = 15;

/// True when an `ss`/`ps`-reported process name is this product: the exact
/// app name, or its 15-char comm truncation.
fn process_name_matches(name: &str, app_name: &str) -> bool {
    name == app_name || app_name.get(..MAX_COMM_LENGTH) == Some(name)
}

/// Parse `ss -lxp` output into the product daemons listening on unix sockets
/// (TS `parseSsListeners`): LISTEN rows with a unix socket path (a file, or
/// an abstract name spelling a path, shown as `@/...`) and an owner
/// process named like the app.
pub(crate) fn parse_ss_listeners(stdout: &str, app_name: &str) -> Vec<DiscoveredDaemonProcess> {
    let mut daemons = Vec::new();
    for line in stdout.split('\n') {
        let mut fields = line.split_whitespace();
        if fields.nth(1) != Some("LISTEN") {
            continue;
        }
        let Some(socket_path) = fields.nth(2) else {
            continue;
        };
        let socket_path = socket_path.strip_prefix('@').unwrap_or(socket_path);
        if !socket_path.starts_with('/') {
            continue;
        }
        let Some((name, pid)) = ss_listener_owner(line) else {
            continue;
        };
        if !process_name_matches(name, app_name) {
            continue;
        }
        daemons.push(DiscoveredDaemonProcess {
            pid,
            socket_path: PathBuf::from(socket_path),
            uptime_seconds: None,
        });
    }
    daemons
}

/// `users:(("name",pid=123,...))` -- the first owner of a listening socket.
fn ss_listener_owner(line: &str) -> Option<(&str, u32)> {
    let (_, rest) = line.split_once("users:((\"")?;
    let name = rest.split('"').next()?;
    let pid = rest
        .find("pid=")
        .and_then(|at| rest[at + 4..].split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok())?;
    Some((name, pid))
}

/// Parse `lsof -nP -F pn -U` output into listening unix socket owners, one
/// per (pid, socket) pair (TS `parseLsofListeners`).
pub(crate) fn parse_lsof_listeners(stdout: &str) -> Vec<DiscoveredDaemonProcess> {
    let mut daemons = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut pid: Option<u32> = None;
    for line in stdout.split('\n') {
        let Some(field) = line.chars().next() else {
            continue;
        };
        let value = &line[1..];
        if field == 'p' {
            pid = value.parse().ok();
        } else if field == 'n' && value.starts_with('/') {
            let Some(pid) = pid else { continue };
            let socket_path = Path::new(value);
            if seen.insert((pid, socket_path)) {
                daemons.push(DiscoveredDaemonProcess {
                    pid,
                    socket_path: socket_path.to_owned(),
                    uptime_seconds: None,
                });
            }
        }
    }
    daemons
}

/// Parse `ps -axo pid=,comm=,args=` output into pids whose command or argv0
/// names this product (TS `parseEukheProcessIds`).
pub(crate) fn parse_eukhe_process_ids(stdout: &str, app_name: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    for line in stdout.split('\n') {
        let mut fields = line.split_whitespace();
        let Some(pid) = fields.next().and_then(|value| value.parse().ok()) else {
            continue;
        };
        let is_product = |path: &str| {
            let name = Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            process_name_matches(name, app_name)
        };
        let command = fields.next().unwrap_or_default();
        let argv0 = fields.next().unwrap_or_default();
        if is_product(command) || is_product(argv0) {
            pids.push(pid);
        }
    }
    pids
}

/// Parse `ps -o pid=,etimes=` output into a pid -> uptime-seconds map
/// (TS `parsePsEtimes`).
pub(crate) fn parse_ps_etimes(stdout: &str) -> HashMap<u32, u64> {
    let mut uptimes = HashMap::new();
    for line in stdout.split('\n') {
        let trimmed = line.trim();
        let mut fields = trimmed.split_whitespace();
        let (Some(pid), Some(seconds)) = (fields.next(), fields.next()) else {
            continue;
        };
        if let (Ok(pid), Ok(seconds)) = (pid.parse(), seconds.parse()) {
            uptimes.insert(pid, seconds);
        }
    }
    uptimes
}

/// Run one command, capturing stdout; a missing tool or failure yields None
/// (TS `spawnSyncHidden` + error/status guards).
pub(super) fn capture_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        None
    }
}

/// Union of discovered processes by pid + socket (TS `mergeDiscoveredDaemonProcesses`).
pub(crate) fn merge_discovered(
    groups: &[Vec<DiscoveredDaemonProcess>],
) -> Vec<DiscoveredDaemonProcess> {
    let mut by_identity = std::collections::HashMap::new();
    for group in groups {
        for daemon in group {
            by_identity.insert((daemon.pid, daemon.socket_path.clone()), daemon.clone());
        }
    }
    by_identity.into_values().collect()
}

/// Every live process and the unix-socket inodes it holds, from
/// `/proc/<pid>/fd/*` symlinks shaped `socket:[<inode>]`, with the pid's
/// `/proc/<pid>/comm` name. Ascending pid order keeps the census
/// deterministic; processes whose fd directory or comm cannot be read
/// (permission, or the process exited mid-scan) are skipped silently.
#[cfg(target_os = "linux")]
pub(super) fn proc_socket_inodes() -> Vec<(u32, String, std::collections::HashSet<String>)> {
    let mut processes = Vec::new();
    for entry in directory_entries("/proc") {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        let inodes = directory_entries(format!("/proc/{pid}/fd"))
            .filter_map(|fd| fd.path().read_link().ok())
            .filter_map(|target| {
                target
                    .to_str()?
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')
                    .map(str::to_owned)
            })
            .collect();
        processes.push((pid, comm.trim_end().to_string(), inodes));
    }
    processes.sort_by_key(|process| process.0);
    processes
}

/// The dependency-free Linux listening census (operator-mandated fallback
/// for tool-less root-user systems): map
/// `/proc/net/unix` listeners to their owning pids and keep those whose
/// comm name is this product. Visibility matches `ss -lxp`: uid 0 sees
/// every daemon on the machine, an unprivileged user only its own -- other
/// users' `/proc/<pid>/fd` is unreadable, exactly the pid info `ss` hides
/// from non-root callers. TS has no equivalent fallback (`daemon-ps.ts`
/// yields nothing without `ss`/`lsof`), so the three discovery e2e tests
/// fail on stock root-user Linux images that ship neither tool.
#[cfg(target_os = "linux")]
fn scan_proc_listeners(app_name: &str) -> Vec<DiscoveredDaemonProcess> {
    let Ok(unix) = std::fs::read("/proc/net/unix") else {
        return Vec::new();
    };
    let listeners = eukhe_types::platform::endpoints::parse_proc_net_unix(&unix);
    if listeners.is_empty() {
        return Vec::new();
    }
    let mut daemons = Vec::new();
    for (pid, comm, inodes) in proc_socket_inodes() {
        if !process_name_matches(&comm, app_name) {
            continue;
        }
        for listener in &listeners {
            if inodes.contains(&listener.inode.to_string()) {
                daemons.push(DiscoveredDaemonProcess {
                    pid,
                    socket_path: listener.path.clone(),
                    uptime_seconds: None,
                });
            }
        }
    }
    daemons
}

/// macOS has no `/proc`; the fallback census finds nothing.
#[cfg(not(target_os = "linux"))]
fn scan_proc_listeners(_app_name: &str) -> Vec<DiscoveredDaemonProcess> {
    Vec::new()
}

/// Attach `ps` uptimes to the discovered daemons (TS `enrichUptimes`).
fn enrich_uptimes(mut daemons: Vec<DiscoveredDaemonProcess>) -> Vec<DiscoveredDaemonProcess> {
    if daemons.is_empty() {
        return daemons;
    }
    let pids: Vec<String> = daemons
        .iter()
        .map(|daemon| daemon.pid.to_string())
        .collect();
    let Some(stdout) = capture_stdout("ps", &["-o", "pid=,etimes=", "-p", &pids.join(",")]) else {
        return daemons;
    };
    let uptimes = parse_ps_etimes(&stdout);
    for daemon in &mut daemons {
        daemon.uptime_seconds = uptimes.get(&daemon.pid).copied();
    }
    daemons
}

/// Every listening product daemon the OS reports inside the given state
/// root (TS `scanAllListeningDaemons`): `ss -lxp` on Linux; `lsof` (by name
/// and by pid) on macOS. The root filter runs here -- before the uptime
/// enrichment and before any caller sees a result -- so a daemon outside the
/// root an invocation was handed is never enumerated as a target, probed,
/// or signaled. Paths on the never-touch list are excluded even when the
/// root itself points at them (see the module docs).
pub(crate) fn scan_all_listening_daemons(
    app_name: &str,
    root: &DaemonStateRoot,
) -> Vec<DiscoveredDaemonProcess> {
    let machine_wide = scan_listening_daemons_machine_wide(app_name);
    let in_root: Vec<DiscoveredDaemonProcess> = machine_wide
        .into_iter()
        .filter(|daemon| state_root_matches(root, &daemon.socket_path))
        .collect();
    enrich_uptimes(in_root)
}

/// The raw OS census, machine-wide (TS `scanAllListeningDaemons`): callers
/// must filter to a state root before acting on any result. The `/proc`
/// fallback joins the `lsof` groups so a system with neither `ss` nor
/// `lsof` (the stock root-user Linux images the gate runs on) still gets a
/// real census instead of a silently empty one.
fn scan_listening_daemons_machine_wide(app_name: &str) -> Vec<DiscoveredDaemonProcess> {
    if let Some(stdout) = capture_stdout("ss", &["-lxp"]) {
        return parse_ss_listeners(&stdout, app_name);
    }
    let lsof = |selector: &str, value: &str| {
        capture_stdout("lsof", &["-nP", "-F", "pn", "-U", "-a", selector, value])
            .map_or_default(|stdout| parse_lsof_listeners(&stdout))
    };
    let by_name = lsof("-c", app_name);
    let by_pid = capture_stdout("ps", &["-axo", "pid=,comm=,args="])
        .map(|stdout| parse_eukhe_process_ids(&stdout, app_name))
        .filter(|pids| !pids.is_empty())
        .map_or_default(|pids| {
            let pid_list = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            lsof("-p", &pid_list)
        });
    let from_proc = scan_proc_listeners(app_name);
    merge_discovered(&[by_name, by_pid, from_proc])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ss text parse and the /proc parse agree on the same listeners,
    /// a socket file and an abstract socket named by a path: same paths.
    #[cfg(target_os = "linux")]
    #[test]
    fn proc_and_ss_parsers_agree_on_listeners() {
        let ss_lines = "u_str LISTEN 0      4096   /tmp/agent/daemon.sock 21049121            * 0    users:((\"eukhe\",pid=123,fd=14))\n\
u_str LISTEN 0      4096   @/home/u/.eukhe/run/daemon.sock 21049122            * 0    users:((\"eukhe\",pid=124,fd=14))\n";
        let ss = parse_ss_listeners(ss_lines, "eukhe");
        let proc_rows = eukhe_types::platform::endpoints::parse_proc_net_unix(
            b"Num RefCount Protocol Flags Type St Inode Path\n\
0000000047ecc27d: 00000002 00000000 00010000 0001 01  9703 /tmp/agent/daemon.sock\n\
0000000047ecc27e: 00000002 00000000 00010000 0001 01  9704 @/home/u/.eukhe/run/daemon.sock\n",
        );
        assert_eq!(
            ss.iter()
                .map(|daemon| (daemon.pid, daemon.socket_path.clone()))
                .collect::<Vec<_>>(),
            vec![
                (123, PathBuf::from("/tmp/agent/daemon.sock")),
                (124, PathBuf::from("/home/u/.eukhe/run/daemon.sock")),
            ]
        );
        assert_eq!(
            proc_rows
                .into_iter()
                .map(|row| row.path)
                .collect::<Vec<_>>(),
            vec![
                PathBuf::from("/tmp/agent/daemon.sock"),
                PathBuf::from("/home/u/.eukhe/run/daemon.sock"),
            ]
        );
    }

    #[test]
    fn ss_parse_skips_foreign_process_names() {
        let sample = "u_str LISTEN 0      4096   /tmp/bus.sock 1 * 0    users:((\"dbus-daemon\",pid=7,fd=3))\n";
        assert!(parse_ss_listeners(sample, "eukhe").is_empty());
    }
}
