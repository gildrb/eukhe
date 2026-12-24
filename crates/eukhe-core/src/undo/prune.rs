use std::path::Path;
use std::time::{Duration, SystemTime};

/// # Errors
pub fn prune_snapshots(
  dir: &Path,
  keep_days: u64,
  now: SystemTime,
  keep: &str,
) -> std::io::Result<Vec<String>> {
  let Some(entries) = super::existing(std::fs::read_dir(dir))? else {
    return Ok(Vec::new());
  };
  let horizon = now
    .checked_sub(Duration::from_secs(keep_days.saturating_mul(24 * 60 * 60)))
    .unwrap_or(SystemTime::UNIX_EPOCH);
  let keep = format!("{keep}.git");
  let mut removed = Vec::new();
  for entry in entries {
    let entry = entry?;
    let name = entry.file_name().to_string_lossy().into_owned();
    let meta = entry.metadata()?;
    let old = meta.modified().is_ok_and(|modified| modified < horizon);
    let repository = Path::new(&name)
      .extension()
      .is_some_and(|extension| extension == "git");
    if meta.is_dir() && repository && name != keep && old {
      std::fs::remove_dir_all(entry.path())?;
      removed.push(name);
    }
  }
  removed.sort();
  Ok(removed)
}
