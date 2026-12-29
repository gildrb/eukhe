use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use crate::palette::{
  read_theme, Palette, ThemeFileError, BUILTIN_THEME_NAMES, DEFAULT_THEME_NAME,
};
use crate::rules::{Cause, Choice, Outcome, Picked, RawSource, RawTheme, ThemeRules};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeSources {
  pub registered: Vec<PathBuf>,
  pub custom_dir: Option<PathBuf>,
  pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPalette {
  pub palette: Palette,
  pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
  Registered,
  Custom,
}

struct Load {
  path: PathBuf,
  origin: Origin,
  theme: Result<RawTheme, ThemeFileError>,
}

struct Catalog {
  loads: Vec<Load>,
  warnings: Vec<String>,
}

impl Catalog {
  fn pick(&self, name: &str, rules: ThemeRules) -> Picked {
    let sources: Vec<RawSource<'_>> = self
      .loads
      .iter()
      .map(|load| RawSource {
        custom: matches!(load.origin, Origin::Custom),
        stem: load.path.file_stem().and_then(std::ffi::OsStr::to_str),
        theme: load.theme.as_ref().ok(),
      })
      .collect();
    (rules.resolve)(name, &sources)
  }

  fn failure(&self, at: usize, outcomes: &[Outcome]) -> String {
    let load = &self.loads[at];
    match (&load.theme, outcomes.get(at)) {
      (Err(error), _) => error.to_string(),
      (Ok(_), Some(Outcome::Invalid(reason))) => {
        format!("Invalid theme {}: {reason}", load.path.display())
      }
      (Ok(_), Some(Outcome::Loaded | Outcome::NoTheme) | None) => {
        panic!("the rules name {} as failed", load.path.display())
      }
    }
  }

  fn name(&self, at: usize) -> &str {
    self.loads[at]
      .theme
      .as_ref()
      .map_or("", |theme| theme.name.as_str())
  }
}

impl ThemeSources {
  /// # Panics
  #[must_use]
  pub fn resolve(&self, name: &str, rules: ThemeRules) -> ResolvedPalette {
    let mut catalog = self.catalog();
    let picked = catalog.pick(name, rules);
    let catalog_warnings = std::mem::take(&mut catalog.warnings);
    let mut warnings = Vec::new();
    if let Some(cause) = picked.cause {
      let reason = match cause {
        Cause::Failed(at) => catalog.failure(at, &picked.outcomes),
        Cause::NotFound => format!("Theme not found: {name}"),
      };
      warnings.push(format!(
        "Theme \"{name}\" unavailable, using \"{DEFAULT_THEME_NAME}\": {reason}"
      ));
    }
    warnings.extend(self.diagnostics.iter().cloned());
    warnings.extend(catalog_warnings);
    warnings.extend(picked.clashes.iter().map(|&(at, winner)| {
      format!(
        "Theme name \"{}\" collision: {} (using {})",
        catalog.name(at),
        catalog.loads[at].path.display(),
        catalog.loads[winner].path.display()
      )
    }));
    warnings.extend(
      picked
        .broken
        .iter()
        .map(|&at| catalog.failure(at, &picked.outcomes)),
    );
    let palette = match picked.theme {
      Choice::Builtin(at) => Palette::builtin(BUILTIN_THEME_NAMES[at], rules)
        .expect("the rules name a builtin by its index"),
      Choice::File(_, palette) => *palette,
    };
    ResolvedPalette { palette, warnings }
  }

  #[must_use]
  pub fn available_names(&self, rules: ThemeRules) -> Vec<String> {
    let catalog = self.catalog();
    let picked = catalog.pick("", rules);
    let mut names: BTreeSet<String> = BUILTIN_THEME_NAMES
      .iter()
      .map(ToString::to_string)
      .collect();
    names.extend(
      picked
        .outcomes
        .iter()
        .zip(&catalog.loads)
        .filter(|(outcome, _)| matches!(outcome, Outcome::Loaded))
        .map(|(_, load)| {
          load
            .theme
            .as_ref()
            .map_or("", |t| t.name.as_str())
            .to_string()
        }),
    );
    names.into_iter().collect()
  }

  fn catalog(&self) -> Catalog {
    let (registered, mut warnings) = entries_into_parts(registered_entries(&self.registered));
    let (custom, custom_warnings) = self
      .custom_dir
      .as_deref()
      .map_or_else(Default::default, |dir| {
        entries_into_parts(custom_entries(dir))
      });
    warnings.extend(custom_warnings);
    let (files, file_count) = truncate_files(dedupe(registered.into_iter().chain(custom)));
    if let Some(file_count) = file_count {
      warnings.push(format!(
        "{file_count} theme files found; only the first {MAX_THEME_FILES} are read"
      ));
    }
    let loads = files
      .into_iter()
      .map(|(path, origin)| Load {
        theme: read_theme(&path),
        path,
        origin,
      })
      .collect();
    Catalog { loads, warnings }
  }
}

const MAX_THEME_FILES: usize = 4096;

#[derive(Debug)]
enum Entry {
  Files(Vec<(PathBuf, PathBuf, Origin)>),
  Warning(String),
}

fn keyed_files(files: Vec<PathBuf>, origin: Origin) -> Entry {
  Entry::Files(
    files
      .into_iter()
      .map(|path| {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        (path, key, origin)
      })
      .collect(),
  )
}

fn entries_into_parts(entries: Vec<Entry>) -> (Vec<(PathBuf, PathBuf, Origin)>, Vec<String>) {
  entries.into_iter().fold(
    (Vec::new(), Vec::new()),
    |(mut files, mut warnings), entry| {
      match entry {
        Entry::Files(found) => files.extend(found),
        Entry::Warning(warning) => warnings.push(warning),
      }
      (files, warnings)
    },
  )
}

fn dedupe(files: impl IntoIterator<Item = (PathBuf, PathBuf, Origin)>) -> Vec<(PathBuf, Origin)> {
  let mut seen = HashSet::new();
  files
    .into_iter()
    .filter_map(|(path, key, origin)| seen.insert(key).then_some((path, origin)))
    .collect()
}

fn truncate_files(mut files: Vec<(PathBuf, Origin)>) -> (Vec<(PathBuf, Origin)>, Option<usize>) {
  let count = files.len();
  let truncated = (count > MAX_THEME_FILES).then_some(count);
  files.truncate(MAX_THEME_FILES);
  (files, truncated)
}

fn registered_entries(registered: &[PathBuf]) -> Vec<Entry> {
  registered
    .iter()
    .map(|path| match std::fs::metadata(path) {
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
        Entry::Warning(format!("Theme path does not exist: {}", path.display()))
      }
      Err(error) => Entry::Warning(format!(
        "Failed to read theme path {}: {error}",
        path.display()
      )),
      Ok(metadata) if metadata.is_dir() => (theme_files_in(path)).map_or_else(
        |error| {
          Entry::Warning(format!(
            "Failed to read theme directory {}: {error}",
            path.display()
          ))
        },
        |files| keyed_files(files, Origin::Registered),
      ),
      Ok(_) if is_json_file_name(path) => keyed_files(vec![path.clone()], Origin::Registered),
      Ok(_) => Entry::Warning(format!("Theme path is not a JSON file: {}", path.display())),
    })
    .collect()
}

fn custom_entries(dir: &Path) -> Vec<Entry> {
  theme_files_in(dir).map_or_else(
    |error| {
      if error.kind() == std::io::ErrorKind::NotFound {
        Vec::new()
      } else {
        vec![Entry::Warning(format!(
          "Failed to read theme directory {}: {error}",
          dir.display()
        ))]
      }
    },
    |files| vec![keyed_files(files, Origin::Custom)],
  )
}

fn is_json_file_name(path: &Path) -> bool {
  path
    .extension()
    .is_some_and(|extension| extension == "json")
}

fn theme_files_in(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
  let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
    .map(|entry| entry.map(|entry| entry.path()))
    .collect::<std::io::Result<Vec<_>>>()?
    .into_iter()
    .filter(|path| is_json_file_name(path) && !path.is_dir())
    .collect();
  files.sort();
  Ok(files)
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
