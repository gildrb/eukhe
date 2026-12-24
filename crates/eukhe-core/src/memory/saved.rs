use std::fs::{self, File};
use std::io;
use std::path::Path;

use eukhe_types::pi_ai::ImageContent;

use super::store::{optional, write_synced, LoadMode, Loaded, Store};
use super::view::Part;
use crate::platform::fs::sync_directory;

pub(crate) const VIEW_FILE: &str = "view.json";
pub(crate) const IMAGES_DIR: &str = "images";

pub(super) fn open(
  dir: &Path,
  mode: LoadMode,
) -> anyhow::Result<(Store, Loaded, Option<Vec<Part>>)> {
  let (store, mut loaded) = Store::open(dir, mode)?;
  let view = match load_view(dir) {
    Ok(view) => view,
    Err(error) => {
      let file = match mode {
        LoadMode::ReadOnly => "saved view",
        LoadMode::Repair if error.kind() == io::ErrorKind::InvalidData => VIEW_FILE,
        LoadMode::Repair => {
          return Err(anyhow::Error::new(error).context(format!("cannot read {VIEW_FILE}")));
        }
      };
      loaded
        .problems
        .push(format!("ignored a damaged {file}: {error}"));
      None
    }
  };
  Ok((store, loaded, view))
}

/// # Errors
fn load_view(dir: &Path) -> io::Result<Option<Vec<Part>>> {
  let pairs: Option<Vec<(u32, u64)>> = read_json(&dir.join(VIEW_FILE))?;
  Ok(pairs.map(|pairs| pairs.into_iter().map(|(l, i)| Part { l, i }).collect()))
}

/// # Errors
pub(crate) fn save_view(dir: &Path, parts: &[Part]) -> io::Result<()> {
  let pairs: Vec<(u32, u64)> = parts.iter().map(|part| (part.l, part.i)).collect();
  write_atomic(dir, VIEW_FILE, &pairs)
}

/// # Errors
pub(crate) fn save_images(dir: &Path, id: u64, images: &[ImageContent]) -> io::Result<()> {
  let images_dir = dir.join(IMAGES_DIR);
  let name = format!("{id}.json");
  if images.is_empty() {
    if optional(fs::remove_file(images_dir.join(&name)))?.is_some() {
      sync_directory(&images_dir)?;
    }
    return Ok(());
  }
  if !images_dir.is_dir() {
    fs::create_dir_all(&images_dir)?;
    sync_directory(dir)?;
  }
  write_atomic(&images_dir, &name, images)
}

/// # Errors
pub(crate) fn load_images(dir: &Path, id: u64) -> io::Result<Vec<ImageContent>> {
  Ok(read_json(&dir.join(IMAGES_DIR).join(format!("{id}.json")))?.unwrap_or_default())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
  let Some(bytes) = optional(fs::read(path))? else {
    return Ok(None);
  };
  serde_json::from_slice(&bytes)
    .map(Some)
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_atomic<T: serde::Serialize + ?Sized>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
  let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
  let temp = dir.join(format!(".{name}.tmp"));
  let mut file = File::create(&temp)?;
  write_synced(&mut file, &bytes)?;
  drop(file);
  fs::rename(&temp, dir.join(name))?;
  sync_directory(dir)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_saved_view_loads_back_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let parts = vec![
      Part { l: 3, i: 0 },
      Part { l: 1, i: 4 },
      Part { l: 0, i: 10 },
    ];
    let before = load_view(dir.path()).unwrap();
    save_view(dir.path(), &parts).unwrap();
    assert_eq!(
      (
        before,
        load_view(dir.path()).unwrap(),
        fs::read_to_string(dir.path().join(VIEW_FILE)).unwrap(),
        dir.path().join(format!(".{VIEW_FILE}.tmp")).exists()
      ),
      (None, Some(parts), "[[3,0],[1,4],[0,10]]".to_string(), false)
    );
  }
}
