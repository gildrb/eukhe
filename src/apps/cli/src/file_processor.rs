use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use eukhe_types::pi_ai::ImageContent;

const DEFAULT_MAX_BYTES: usize = 4_500_000;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ProcessedFiles {
  pub text: String,
  pub images: Vec<ImageContent>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileProcessingError {
  pub message: String,
}

pub fn process_file_arguments(
  file_args: &[String],
  cwd: &Path,
  auto_resize_images: bool,
) -> Result<ProcessedFiles, FileProcessingError> {
  let mut processed = ProcessedFiles::default();
  for file_arg in file_args {
    let resolved =
      eukhe_core::execution::read_path::resolve_read_path(file_arg, &cwd.to_string_lossy());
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
