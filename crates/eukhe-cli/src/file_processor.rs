use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eukhe_types::pi_ai::ImageContent;

/// TS `DEFAULT_MAX_BYTES`: 4.5MB of base64 payload, headroom below the
/// provider's 5MB limit.
const DEFAULT_MAX_BYTES: usize = 4_500_000;

/// The expanded first prompt: @file text blocks joined into one string,
/// plus the image attachments.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ProcessedFiles {
  pub text: String,
  pub images: Vec<ImageContent>,
}

/// A file-argument failure: the exact stderr line TS prints before
/// `process.exit(1)`.
#[derive(Debug, Clone, PartialEq)]
pub struct FileProcessingError {
  pub message: String,
}

/// Expand the `@file` arguments (TS `processFileArguments`): every
/// argument resolves against the cwd (with the TS macOS filename
/// variants), a missing file fails the run, an empty file is skipped, an
/// image attaches as base64, and anything else embeds as a `<file name>`
/// text block.
pub fn process_file_arguments(
  file_args: &[String],
  cwd: &Path,
  auto_resize_images: bool,
) -> Result<ProcessedFiles, FileProcessingError> {
  let mut processed = ProcessedFiles::default();
  for file_arg in file_args {
    let resolved = eukhe_core::read_path::resolve_read_path(file_arg, &cwd.to_string_lossy());
    let absolute_path = PathBuf::from(&resolved);
    let Ok(metadata) = std::fs::metadata(&absolute_path) else {
      return Err(::core::convert::Into::into(FileProcessingError {
        message: format!("Error: File not found: {resolved}"),
      }));
    };
    if metadata.len() == 0 {
      continue;
    }
    match eukhe_tui::image_load::load_image_from_path(&absolute_path) {
      // An image: attach the payload (the same sniff the paste path
      // uses), with the auto-resize setting gating the size limit.
      Ok(Some(image)) => {
        if auto_resize_images && image.data.len() > DEFAULT_MAX_BYTES {
          let _ = writeln!(
                    processed.text,
                    "<file name=\"{resolved}\">[Image omitted: could not be resized below the inline image size limit.]</file>"
                );
          continue;
        }
        processed.images.push(ImageContent {
          data: image.data,
          mime_type: image.mime_type,
        });
        let _ = writeln!(processed.text, "<file name=\"{resolved}\"></file>");
      }
      Ok(None) => {
        let bytes = std::fs::read(&absolute_path).map_err(|error| FileProcessingError {
          message: format!("Error: Could not read file {resolved}: {error}"),
        })?;
        let content = String::from_utf8_lossy(&bytes);
        let _ = writeln!(
          processed.text,
          "<file name=\"{resolved}\">\n{content}\n</file>"
        );
      }
      Err(error) => {
        return Err(FileProcessingError {
          message: format!("Error: Could not read file {resolved}: {error}"),
        });
      }
    }
  }
  Ok(processed)
}

#[cfg(test)]
#[path = "file_processor_tests.rs"]
mod tests;
