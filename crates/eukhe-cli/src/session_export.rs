use std::path::Path;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::resources::ThemePathOptions;

use crate::args::Args;

/// Why the export did not run; the main entry prints it as `Error: ...`.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SessionExportError {
  #[error("starting the export runtime: {0}")]
  Runtime(#[source] std::io::Error),
  #[error("{0:#}")]
  Export(#[source] anyhow::Error),
}

/// Run the export and print the TS output: the written path on success
/// (`Exported to: ...`), the error message on failure (the main entry's
/// `Error: ...` prefix + exit 1). Theme warnings print before it.
pub(crate) fn run(parsed: &Args, cwd: &Path, agent_dir: &Path) -> Result<i32, SessionExportError> {
  let Some(input) = parsed.export.as_deref() else {
    return Ok(crate::public_command::usage_failure_line(
      "--export requires a value",
      "Usage: eukhe session export <file> [output]",
    ));
  };
  let output = parsed.messages.first().map(String::as_str);
  let sources = eukhe_core::resources::theme_sources(&ThemePathOptions {
    cwd: cwd.to_path_buf(),
    agent_dir: agent_dir.to_path_buf(),
    additional_theme_paths: parsed.themes.iter().map(|path| cwd.join(path)).collect(),
    no_themes: parsed.no_themes,
  });
  let theme = eukhe_core::settings::SettingsManager::create(cwd, agent_dir)
    .get_theme()
    .unwrap_or_default();
  let resolved = sources.resolve(&theme, eukhe_core::theme_rules::THEME_RULES);
  for warning in &resolved.warnings {
    eprintln!("Warning: {warning}");
  }
  let runtime =
    crate::public_command::current_thread_runtime().map_err(SessionExportError::Runtime)?;
  let exported = runtime.block_on(eukhe_core::export_html::export_from_path(
    Path::new(input),
    output,
    &resolved.palette,
    &BACKGROUND_CONTEXT,
  ));
  exported.map_or_else(
    |error| Err(SessionExportError::Export(error)),
    |path| {
      println!("Exported to: {path}");
      Ok(0)
    },
  )
}

#[cfg(test)]
#[path = "session_export_tests.rs"]
mod tests;
