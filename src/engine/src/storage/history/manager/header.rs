use super::{Path, SessionHeader};

#[must_use]
pub fn read_session_header(file_path: &Path) -> Option<SessionHeader> {
  read_session_header_checked(file_path).ok().flatten()
}

pub(crate) fn read_session_header_checked(
  file_path: &Path,
) -> super::super::discovery::ListingResult<Option<SessionHeader>> {
  use std::io::{BufRead, Read};
  const HEADER_LIMIT: u64 = 16 * 1024 * 1024;
  let Ok(file) = std::fs::File::open(file_path) else {
    return Ok(None);
  };
  let mut line = Vec::new();
  let Ok(n) = std::io::BufReader::new(file)
    .take(HEADER_LIMIT + 1)
    .read_until(b'\n', &mut line)
  else {
    return Ok(None);
  };
  if n as u64 > HEADER_LIMIT {
    return Err(super::super::discovery::SessionSelectorError::HeaderLimit(
      file_path.to_owned(),
    ));
  }
  Ok(
    serde_json::from_slice::<SessionHeaderWrapper>(&line)
      .ok()
      .map(|wrapper| wrapper.header),
  )
}

#[derive(serde::Deserialize)]
struct SessionHeaderWrapper {
  #[serde(flatten)]
  header: SessionHeader,
}

pub(super) fn is_valid_rlm_depth(value: Option<u64>) -> bool {
  value.is_some_and(|depth| depth < u64::MAX)
}

pub(super) fn root_rlm_depth_from_env() -> u64 {
  match std::env::var("RLM_DEPTH") {
    Ok(value) if value.is_empty() => 0,
    Ok(value) => value
      .parse::<u64>()
      .ok()
      .filter(|depth| is_valid_rlm_depth(Some(*depth)))
      .unwrap_or_else(|| panic!("RLM_DEPTH must be a non-negative integer")),
    Err(_) => 0,
  }
}
