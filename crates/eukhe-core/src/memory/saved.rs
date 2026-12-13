//! The chat's saved state beside its logs: `view.json`, the live view as
//! `[l, i]` pairs (§3.2: a cache of the fold of the logs, saved on every
//! change), and `images/<i>.json`, the images message `i` carried (§5:
//! `zoom(id, 1)` gives a message whole, with its images). Each
//! file is replaced atomically: written to a temporary file, fsynced,
//! renamed over the old one, and the directory fsynced.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use eukhe_types::pi_ai::ImageContent;

use super::store::{optional, write_synced, LoadMode, Loaded, Store};
use super::view::Part;
use crate::platform::fs::sync_directory;

/// The saved view.
pub(crate) const VIEW_FILE: &str = "view.json";
/// The directory of the messages' images.
pub(crate) const IMAGES_DIR: &str = "images";

/// Read the cache after both streams. A browser can ignore any cache
/// failure; the owner must not replace a file it could not read.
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
                    return Err(
                        anyhow::Error::new(error).context(format!("cannot read {VIEW_FILE}"))
                    );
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

/// The saved view's parts, `None` when the chat has never saved one.
///
/// # Errors
///
/// Returns an error when the file exists but cannot be read or parsed.
fn load_view(dir: &Path) -> io::Result<Option<Vec<Part>>> {
    let pairs: Option<Vec<(u32, u64)>> = read_json(&dir.join(VIEW_FILE))?;
    Ok(pairs.map(|pairs| pairs.into_iter().map(|(l, i)| Part { l, i }).collect()))
}

/// Replace the saved view.
///
/// # Errors
///
/// Returns an error when the file cannot be written, synced or renamed.
pub(crate) fn save_view(dir: &Path, parts: &[Part]) -> io::Result<()> {
    let pairs: Vec<(u32, u64)> = parts.iter().map(|part| (part.l, part.i)).collect();
    write_atomic(dir, VIEW_FILE, &pairs)
}

/// Save the images of message `id`, before its line is written. A crash
/// in between leaves images no line names: the next message of the same
/// id replaces them, or removes them when it carries none.
///
/// # Errors
///
/// Returns an error when the directory or the file cannot be written,
/// synced, renamed or removed.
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

/// The images of message `id`: none when it carried none (every message
/// logged before images were kept).
///
/// # Errors
///
/// Returns an error when the file exists but cannot be read or parsed.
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

/// Temp file + fsync + rename + directory fsync: a crash leaves the old
/// file or the new one, never half of either.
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

    /// The loaded view is the saved one, and an unsaved chat has none.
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
