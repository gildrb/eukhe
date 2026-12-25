use super::*;

fn build<'a>(version: &'a str, id: &'a str) -> Build<'a> {
  Build { version, id }
}

/// The TS #2458 banner table (interactive-update-relaunch.test.ts) on
/// the order of eukhe builds: the recovered window's row is
/// version-honest.
#[test]
fn the_banner_table_is_the_ts_table() {
  let banners = [
    reconnect_banner(build("1.2.3", "a"), build("1.2.3", "a")),
    reconnect_banner(build("1.2.3", "a"), build("2.0.0", "b")),
    reconnect_banner(build("1.2.3-beta.1", "a"), build("1.2.3", "b")),
    reconnect_banner(build("1.2.3", "a"), build("1.2.3-beta.1", "b")),
    reconnect_banner(build("0.10.40", "a"), build("0.9.9-main.46", "b")),
    reconnect_banner(build("0.9.9-main.46", "a"), build("0.10.40", "b")),
  ];
  assert_eq!(
            banners,
            [
                ("Daemon restarted (v1.2.3) - reconnected".to_string(), StatusKind::Info),
                ("Daemon restarted (v2.0.0), this window still runs v1.2.3 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
                ("Daemon restarted (v1.2.3), this window still runs v1.2.3-beta.1 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
                ("Daemon restarted (v1.2.3-beta.1), this window runs v1.2.3.".to_string(), StatusKind::Info),
                ("Daemon restarted (v0.9.9-main.46), this window runs v0.10.40.".to_string(), StatusKind::Info),
                ("Daemon restarted (v0.10.40), this window still runs v0.9.9-main.46 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
            ]
        );
}

/// A same-version daemon of another build is not this window's build:
/// the banner names it and advises the restart (F19).
#[test]
fn another_build_of_this_version_is_named_in_the_banner() {
  let another_build_banner = "Daemon restarted (v1.2.3 (another build)), this window still runs v1.2.3 - restart the window to pick up the update.";
  assert_eq!(
    reconnect_banner(build("1.2.3", "a"), build("1.2.3", "b")),
    (another_build_banner.to_string(), StatusKind::Warning)
  );
}
