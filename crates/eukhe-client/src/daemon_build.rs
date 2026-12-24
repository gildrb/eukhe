use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::Entry;
use eukhe_types::daemon::{DAEMON_PROTOCOL_VERSION, DAEMON_SCHEMA_ID};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
  Interactive,
  Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build<'a> {
  pub version: &'a str,
  pub id: &'a str,
}

impl Build<'static> {
  pub const THIS: Self = Self {
    version: eukhe_build_info::VERSION,
    id: eukhe_build_info::DAEMON_BUILD_ID,
  };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wire<'a> {
  pub(crate) protocol_version: u64,
  pub(crate) schema_id: &'a str,
}

impl Wire<'static> {
  pub(crate) const THIS: Self = Self {
    protocol_version: DAEMON_PROTOCOL_VERSION,
    schema_id: DAEMON_SCHEMA_ID,
  };
}

impl Wire<'_> {
  pub(crate) fn speaks(&self, hello: &Value) -> bool {
    hello
      .get("protocol")
      .and_then(|protocol| protocol.get("version"))
      .and_then(Value::as_u64)
      == Some(self.protocol_version)
      && hello.get("schemaId").and_then(Value::as_str) == Some(self.schema_id)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
  Same,
  Older,
  Newer,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replacement {
  Replace,
  Keep(Relation),
}

const VERSION_CHARS: usize = 65;

fn version_head(version: &str) -> &str {
  version
    .char_indices()
    .nth(VERSION_CHARS)
    .map_or(version, |(end, _)| &version[..end])
}

fn write_builds(writer: &mut Writer, client: Build<'_>, daemon: Build<'_>) {
  writer
    .str(version_head(client.version))
    .str(version_head(daemon.version))
    .bool(client.id == daemon.id);
}

fn read_relation(reader: &mut Reader<'_>) -> Result<Relation, WireError> {
  Ok(match reader.tag_of(4, "a Rel tag")? {
    0 => Relation::Same,
    1 => Relation::Older,
    2 => Relation::Newer,
    3..=u32::MAX => Relation::Other,
  })
}

#[must_use]
pub fn relation(client: Build<'_>, daemon: Build<'_>) -> Relation {
  eukhe_bend::decide(
    Entry::Replace,
    |writer| {
      writer.tag(0);
      write_builds(writer, client, daemon);
    },
    read_relation,
  )
}

#[must_use]
pub fn replacement_verdict(client: Build<'_>, daemon: Build<'_>, caller: Caller) -> Replacement {
  eukhe_bend::decide(
    Entry::Replace,
    |writer| {
      writer.tag(1);
      write_builds(writer, client, daemon);
      writer.tag(match caller {
        Caller::Interactive => 0,
        Caller::Background => 1,
      });
    },
    |reader| {
      Ok(if reader.tag_of(2, "a Verdict tag")? == 0 {
        Replacement::Replace
      } else {
        Replacement::Keep(read_relation(reader)?)
      })
    },
  )
}

#[must_use]
pub fn older_client_notice(client: Build<'_>, daemon: Build<'_>) -> String {
  format!(
    "this eukhe (v{}) is older than the running daemon (v{}): update or run `eukhe shutdown`",
    client.version, daemon.version
  )
}

#[must_use]
pub fn permanent_daemon_error(error: &anyhow::Error) -> Option<String> {
  error.chain().find_map(|cause| {
    let text = cause.to_string();
    (text.contains("is older than the running daemon")
      || text.contains("An incompatible Eukhe daemon is running on"))
    .then_some(text)
  })
}

#[must_use]
pub fn kept_daemon_notice(client: Build<'_>, daemon: Build<'_>) -> Option<String> {
  match relation(client, daemon) {
        Relation::Same => None,
        Relation::Older => Some(format!(
            "The background service runs eukhe {}; it restarts on the next idle interactive start (or run: eukhe shutdown).",
            daemon.version
        )),
        Relation::Newer => Some(older_client_notice(client, daemon)),
        Relation::Other => Some(format!(
            "The background service runs another build of eukhe {} ({}); it does not restart automatically (run: eukhe shutdown).",
            daemon.version,
            daemon
                .id
                .strip_prefix(eukhe_build_info::DAEMON_BUILD_ID_PREFIX)
                .unwrap_or(daemon.id)
        )),
    }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn build<'a>(version: &'a str, id: &'a str) -> Build<'a> {
    Build { version, id }
  }

  #[test]
  fn an_older_client_names_the_newer_daemon() {
    let old = build("0.9.9-main.46", "eukhe-daemon-rs-0.9.9-main.46");
    let new = build("0.10.40", "eukhe-daemon-rs-0.10.40+0123456789ab");
    assert_eq!(
            kept_daemon_notice(old, new),
            Some(
                "this eukhe (v0.9.9-main.46) is older than the running daemon (v0.10.40): update or run `eukhe shutdown`"
                    .to_string()
            )
        );
  }

  #[test]
  fn a_huge_version_has_no_rank() {
    let huge = format!("0.1.0-{}", "x".repeat(eukhe_bend::wire::STR_MAX));
    let daemon = build(&huge, "eukhe-daemon-rs-huge");
    let client = build("0.0.1", "eukhe-daemon-rs-0.0.1");
    assert_eq!(
      (
        replacement_verdict(client, daemon, Caller::Interactive),
        relation(daemon, client)
      ),
      (Replacement::Replace, Relation::Newer)
    );
  }

  #[test]
  fn another_build_of_the_same_version_is_kept_and_named() {
    let client = build("0.10.0-dev", "eukhe-daemon-rs-0.10.0-dev+aaaaaaaaaaaa");
    let daemon = build("0.10.0-dev", "eukhe-daemon-rs-0.10.0-dev+bbbbbbbbbbbb");
    assert_eq!(
            (
                replacement_verdict(client, daemon, Caller::Interactive),
                kept_daemon_notice(client, daemon)
            ),
            (
                Replacement::Keep(Relation::Other),
                Some(
                    "The background service runs another build of eukhe 0.10.0-dev (0.10.0-dev+bbbbbbbbbbbb); it does not restart automatically (run: eukhe shutdown)."
                        .to_string()
                )
            )
        );
  }
}
