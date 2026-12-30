use eukhe_bend::wire::{Reader, WireError};
use eukhe_bend::{decide, Entry};

fn read_bool(reader: &mut Reader<'_>) -> Result<bool, WireError> {
  reader.bool()
}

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
