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
mod tests {
  use super::*;

  #[test]
  fn the_core_decides_hosts_and_origins() {
    let allowed = vec!["box.ts.net".to_string()];
    assert_eq!(
      [
        host_allowed("127.0.0.1:8377", &[]),
        host_allowed("Box.ts.net", &allowed),
        host_allowed("evil.example", &allowed),
        same_origin("http://localhost", "localhost:80"),
        same_origin("https://evil.example", "127.0.0.1:8377"),
      ],
      [true, true, false, true, false]
    );
  }
}
