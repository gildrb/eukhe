use eukhe_bend::wire::{Reader, WireError};
use eukhe_bend::{decide, Entry};

/// The core's yes or no.
fn read_bool(reader: &mut Reader<'_>) -> Result<bool, WireError> {
  reader.bool()
}

/// Whether a request's `Host` names a host the dashboard serves.
pub(crate) fn host_allowed(host: &str, allowed_hosts: &[String]) -> bool {
  decide(
    Entry::DashAccess,
    |writer| {
      writer.tag(0).str(host).count(allowed_hosts.len());
      for allowed in allowed_hosts {
        writer.str(allowed);
      }
    },
    read_bool,
  )
}

/// Whether `origin` (the `Origin` header) is the origin of a page served
/// under `host` (the request's `Host`): same host, and the same port once
/// the scheme's default port fills in a missing one.
pub(crate) fn same_origin(origin: &str, host: &str) -> bool {
  decide(
    Entry::DashAccess,
    |writer| {
      writer.tag(1).str(origin).str(host);
    },
    read_bool,
  )
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
