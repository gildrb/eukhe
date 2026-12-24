use std::path::{Path, PathBuf};

use eukhe_bend::rules::glob::{self, IgnoreEntry, IgnoreRule};
use eukhe_bend::{expect_core, Entry};

use super::super::source::path_relative;
use crate::skills::diagnostics::ResourceDiagnostic;
use crate::skills::skill_markdown_name;

const IGNORE_FILE_NAMES: [&str; 3] = [".gitignore", ".ignore", ".fdignore"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillDiscoveryMode {
  Pi,
  Agents,
}

struct DirEntry {
  name: String,
  path: PathBuf,
}

fn read_entries_sorted(dir: &Path) -> Vec<DirEntry> {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return Vec::new();
  };
  let mut entries: Vec<DirEntry> = entries
    .filter_map(std::result::Result::ok)
    .map(|entry| DirEntry {
      name: entry.file_name().to_string_lossy().into_owned(),
      path: entry.path(),
    })
    .collect();
  entries.sort_by(|a, b| a.name.cmp(&b.name));
  entries
}

fn classify(path: &Path) -> (bool, bool) {
  match std::fs::metadata(path) {
    Ok(meta) => (meta.is_dir(), meta.is_file()),
    Err(_) => (false, false),
  }
}

pub(crate) struct IgnoreMatcher {
  rules: Vec<IgnoreRule>,
  scopes: Vec<Option<String>>,
  diagnostics: Vec<ResourceDiagnostic>,
}

const GLOB_SPECIAL: [char; 7] = ['*', '?', '[', ']', '{', '}', '\\'];

impl IgnoreMatcher {
  pub(crate) fn new() -> Self {
    Self {
      rules: Vec::new(),
      scopes: Vec::new(),
      diagnostics: Vec::new(),
    }
  }

  pub(crate) fn add_rules(&mut self, dir: &Path, root: &Path) {
    let relative_dir = path_relative(root, dir);
    let prefix = if relative_dir.is_empty() {
      String::new()
    } else {
      format!("{relative_dir}/")
    };
    for filename in IGNORE_FILE_NAMES {
      let ignore_path = dir.join(filename);
      let content = match std::fs::read_to_string(&ignore_path) {
        Ok(content) => content,
        Err(error) if is_missing(&ignore_path, &error) => continue,
        Err(error) => {
          self.diagnostics.push(ResourceDiagnostic::Warning {
            message: format!(
              "ignore file not read, so every path under its directory is ignored: {error}"
            ),
            path: Some(ignore_path.display().to_string()),
          });
          self.push_everything(&prefix);
          continue;
        }
      };
      content
        .split('\n')
        .flat_map(|line| line.split('\r'))
        .filter_map(|line| prefix_ignore_pattern(line, &prefix).map(|pattern| (line, pattern)))
        .for_each(|(line, pattern)| {
          self.add_pattern(&pattern, line, &prefix, &ignore_path);
        });
    }
  }

  fn add_pattern(&mut self, pattern: &str, line: &str, prefix: &str, ignore_path: &Path) {
    let negated = pattern.starts_with('!');
    let glob = pattern.strip_prefix('!').unwrap_or(pattern);
    let dir_only = glob.ends_with('/');
    let glob = glob.strip_suffix('/').unwrap_or(glob);
    let anchored = glob.contains('/');
    let Err(error) = expect_core(Entry::Glob, glob::check(glob)) else {
      let scoped = !prefix.is_empty()
        && anchored
        && glob.starts_with(prefix)
        && !prefix.contains(GLOB_SPECIAL);
      self.rules.push(IgnoreRule::Glob {
        pattern: glob.to_string(),
        anchored,
        negated,
        dir_only,
      });
      self.scopes.push(scoped.then(|| prefix.to_string()));
      return;
    };
    let effect = if negated {
      "it is not used"
    } else {
      self.push_everything(prefix);
      "every path under its directory is ignored"
    };
    self.diagnostics.push(ResourceDiagnostic::Warning {
      message: format!("ignore rule \"{line}\" is not a valid glob, so {effect}: {error}"),
      path: Some(ignore_path.display().to_string()),
    });
  }

  fn push_everything(&mut self, prefix: &str) {
    self.rules.push(IgnoreRule::Everything {
      prefix: prefix.to_string(),
    });
    self
      .scopes
      .push((!prefix.is_empty()).then(|| prefix.to_string()));
  }

  pub(crate) fn ignored(&self, entries: &[(String, bool)]) -> Vec<bool> {
    let rules = self.deciding(entries);
    if rules.is_empty() {
      return vec![false; entries.len()];
    }
    let entries: Vec<IgnoreEntry<'_>> = entries
      .iter()
      .map(|(path, is_dir)| IgnoreEntry {
        path,
        is_dir: *is_dir,
      })
      .collect();
    expect_core(Entry::Glob, glob::ignored(&rules, &entries))
  }

  fn deciding(&self, entries: &[(String, bool)]) -> Vec<IgnoreRule> {
    self
      .rules
      .iter()
      .zip(&self.scopes)
      .filter(|(_, scope)| {
        scope
          .as_deref()
          .is_none_or(|scope| entries.iter().any(|(path, _)| path.starts_with(scope)))
      })
      .map(|(rule, _)| rule.clone())
      .collect()
  }
}

fn prefix_ignore_pattern(line: &str, prefix: &str) -> Option<String> {
  let trimmed = line.trim();
  if trimmed.is_empty() || trimmed.starts_with('#') {
    return None;
  }

  let mut pattern = line;
  let mut negation = "";
  if let Some(rest) = pattern.strip_prefix('!') {
    negation = "!";
    pattern = rest;
  } else if let Some(rest) = pattern.strip_prefix("\\!") {
    pattern = rest;
  }
  if let Some(rest) = pattern.strip_prefix('/') {
    pattern = rest;
  }

  Some(format!("{negation}{prefix}{pattern}"))
}

fn theme_name(name: &str) -> bool {
  Path::new(name).extension().is_some_and(|ext| ext == "json")
}

fn collect_files(
  dir: &Path,
  accepts_name: fn(&str) -> bool,
  diagnostics: &mut Vec<ResourceDiagnostic>,
  boundary: Option<&Path>,
) -> Vec<PathBuf> {
  let mut matcher = IgnoreMatcher::new();
  let files = collect_files_inner(dir, accepts_name, &mut matcher, dir, boundary);
  diagnostics.append(&mut matcher.diagnostics);
  files
}

struct Listed {
  entry: DirEntry,
  is_dir: bool,
  is_file: bool,
}

fn listing(
  dir: &Path,
  root: &Path,
  matcher: &mut IgnoreMatcher,
  boundary: Option<&Path>,
) -> Vec<Listed> {
  if !dir.exists() {
    return Vec::new();
  }
  matcher.add_rules(dir, root);
  let kept: Vec<Listed> = read_entries_sorted(dir)
    .into_iter()
    .filter(|entry| !entry.name.starts_with('.') && entry.name != "node_modules")
    .filter_map(|entry| {
      if let Some(root) = boundary {
        let Ok(canonical) = entry.path.canonicalize() else {
          return None;
        };
        if !canonical.starts_with(root) {
          matcher.diagnostics.push(ResourceDiagnostic::Error {
            message:
              "package resource not used, so it loads nothing: path escapes the package root"
                .to_string(),
            path: Some(entry.path.display().to_string()),
          });
          return None;
        }
      }
      let (is_dir, is_file) = classify(&entry.path);
      Some(Listed {
        entry,
        is_dir,
        is_file,
      })
    })
    .collect();
  let paths: Vec<(String, bool)> = kept
    .iter()
    .map(|listed| (path_relative(root, &listed.entry.path), listed.is_dir))
    .collect();
  kept
    .into_iter()
    .zip(matcher.ignored(&paths))
    .filter_map(|(listed, ignored)| (!ignored).then_some(listed))
    .collect()
}

fn collect_files_inner(
  dir: &Path,
  accepts_name: fn(&str) -> bool,
  matcher: &mut IgnoreMatcher,
  root: &Path,
  boundary: Option<&Path>,
) -> Vec<PathBuf> {
  listing(dir, root, matcher, boundary)
    .into_iter()
    .flat_map(|listed| {
      if listed.is_dir {
        collect_files_inner(&listed.entry.path, accepts_name, matcher, root, boundary)
      } else if listed.is_file && accepts_name(&listed.entry.name) {
        vec![listed.entry.path]
      } else {
        Vec::new()
      }
    })
    .collect()
}

pub(crate) fn collect_skill_entries(
  dir: &Path,
  mode: SkillDiscoveryMode,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  collect_skill_entries_with_boundary(dir, mode, diagnostics, None)
}

fn collect_skill_entries_with_boundary(
  dir: &Path,
  mode: SkillDiscoveryMode,
  diagnostics: &mut Vec<ResourceDiagnostic>,
  boundary: Option<&Path>,
) -> Vec<PathBuf> {
  let mut matcher = IgnoreMatcher::new();
  let entries = collect_skill_entries_inner(dir, mode, &mut matcher, dir, boundary);
  diagnostics.append(&mut matcher.diagnostics);
  entries
}

fn collect_skill_entries_inner(
  dir: &Path,
  mode: SkillDiscoveryMode,
  matcher: &mut IgnoreMatcher,
  root: &Path,
  boundary: Option<&Path>,
) -> Vec<PathBuf> {
  let mut entries = Vec::new();
  let listed = listing(dir, root, matcher, boundary);

  if let Some(skill) = listed
    .iter()
    .find(|listed| listed.entry.name == "SKILL.md" && listed.is_file)
  {
    entries.push(skill.entry.path.clone());
    return entries;
  }

  for listed in listed {
    if mode == SkillDiscoveryMode::Pi
      && dir == root
      && listed.is_file
      && skill_markdown_name(&listed.entry.name)
    {
      entries.push(listed.entry.path);
    } else if listed.is_dir {
      entries.extend(collect_skill_entries_inner(
        &listed.entry.path,
        mode,
        matcher,
        root,
        boundary,
      ));
    }
  }
  entries
}

pub(crate) fn collect_auto_prompt_entries(
  dir: &Path,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  collect_top_level_files(dir, skill_markdown_name, diagnostics)
}

pub(crate) fn collect_auto_theme_entries(
  dir: &Path,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  collect_top_level_files(dir, theme_name, diagnostics)
}

fn collect_top_level_files(
  dir: &Path,
  accepts_name: fn(&str) -> bool,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  let mut matcher = IgnoreMatcher::new();
  let entries: Vec<PathBuf> = listing(dir, dir, &mut matcher, None)
    .into_iter()
    .filter(|listed| listed.is_file && accepts_name(&listed.entry.name))
    .map(|listed| listed.entry.path)
    .collect();
  diagnostics.append(&mut matcher.diagnostics);
  entries
}

fn is_missing(path: &Path, error: &std::io::Error) -> bool {
  error.kind() == std::io::ErrorKind::NotFound && !path.is_symlink()
}

/// # Errors
pub(crate) fn read_pi_manifest(
  package_root: &Path,
) -> Result<Option<super::ResourceLists>, Box<ResourceDiagnostic>> {
  let package_json = package_root.join("package.json");
  let broken = |reason: PiManifestError| {
    Box::new(ResourceDiagnostic::Error {
      message: format!("package manifest not used, so the package loads nothing: {reason}"),
      path: Some(package_json.display().to_string()),
    })
  };
  let content = match std::fs::read_to_string(&package_json) {
    Ok(content) => content,
    Err(error) if is_missing(&package_json, &error) => return Ok(None),
    Err(error) => return Err(broken(PiManifestError::Read(error))),
  };
  let value: serde_json::Value =
    serde_json::from_str(&content).map_err(|error| broken(PiManifestError::Json(error)))?;
  let Some(package) = value.as_object() else {
    return Err(broken(PiManifestError::NotAnObject));
  };
  let Some(pi) = package.get("pi") else {
    return Ok(None);
  };
  let Some(pi) = pi.as_object() else {
    return Err(broken(PiManifestError::PiNotAnObject));
  };
  let mut lists = super::ResourceLists::default();
  for (kind, list) in super::RESOURCE_TYPES.into_iter().zip(&mut lists) {
    *list = string_array(pi, kind.names().directory).map_err(broken)?;
  }
  Ok(Some(lists))
}

#[derive(Debug, thiserror::Error)]
enum PiManifestError {
  #[error("{0}")]
  Read(#[source] std::io::Error),
  #[error("{0}")]
  Json(#[source] serde_json::Error),
  #[error("package.json is not a JSON object")]
  NotAnObject,
  #[error("\"pi\" is not an object")]
  PiNotAnObject,
  #[error("\"pi.{key}\" is not a list")]
  NotAList { key: &'static str },
  #[error("\"pi.{key}\" has an entry that is not a string")]
  NotAString { key: &'static str },
}

fn string_array(
  pi: &serde_json::Map<String, serde_json::Value>,
  key: &'static str,
) -> Result<Option<Vec<String>>, PiManifestError> {
  let Some(value) = pi.get(key) else {
    return Ok(None);
  };
  let serde_json::Value::Array(entries) = value else {
    return Err(PiManifestError::NotAList { key });
  };
  entries
    .iter()
    .map(|entry| {
      entry
        .as_str()
        .map(str::to_string)
        .ok_or(PiManifestError::NotAString { key })
    })
    .collect::<Result<Vec<String>, PiManifestError>>()
    .map(Some)
}

pub(crate) fn collect_resource_files(
  dir: &Path,
  resource_type: super::ResourceType,
  diagnostics: &mut Vec<ResourceDiagnostic>,
) -> Vec<PathBuf> {
  collect_resource_files_with_boundary(dir, resource_type, diagnostics, None)
}

pub(crate) fn collect_resource_files_bounded(
  dir: &Path,
  resource_type: super::ResourceType,
  diagnostics: &mut Vec<ResourceDiagnostic>,
  root: &Path,
) -> Vec<PathBuf> {
  let Ok(root) = root.canonicalize() else {
    return Vec::new();
  };
  let Ok(dir_canonical) = dir.canonicalize() else {
    return Vec::new();
  };
  if !dir_canonical.starts_with(&root) {
    diagnostics.push(ResourceDiagnostic::Error {
      message: "package resource not used, so it loads nothing: path escapes the package root"
        .to_string(),
      path: Some(dir.display().to_string()),
    });
    return Vec::new();
  }
  collect_resource_files_with_boundary(dir, resource_type, diagnostics, Some(&root))
}

fn collect_resource_files_with_boundary(
  dir: &Path,
  resource_type: super::ResourceType,
  diagnostics: &mut Vec<ResourceDiagnostic>,
  boundary: Option<&Path>,
) -> Vec<PathBuf> {
  match resource_type {
    super::ResourceType::Skills => {
      collect_skill_entries_with_boundary(dir, SkillDiscoveryMode::Pi, diagnostics, boundary)
    }
    super::ResourceType::Prompts => collect_files(dir, skill_markdown_name, diagnostics, boundary),
    super::ResourceType::Themes => collect_files(dir, theme_name, diagnostics, boundary),
  }
}

pub(crate) fn collect_ancestor_agents_skill_dirs(start_dir: &Path) -> Vec<PathBuf> {
  let mut dirs = Vec::new();
  for dir in start_dir.ancestors() {
    dirs.push(dir.join(".agents").join("skills"));
    if dir.join(".git").exists() {
      break;
    }
  }
  dirs
}

#[cfg(test)]
mod tests {
  use super::*;

  fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
    std::fs::write(path, "").expect("the file");
  }

  #[test]
  fn a_listing_gets_only_the_rules_that_can_decide_its_paths() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path();
    let ignore = |dir: &str, text: &str| {
      std::fs::create_dir_all(root.join(dir)).expect("the directory");
      std::fs::write(root.join(dir).join(".gitignore"), text).expect("the ignore file");
    };
    ignore("", "*.tmp\n");
    ignore("a", "*.log\n!keep.log\nbuild/\n**/tmp\n/\n");
    ignore("a[b]", "*.md\n");
    ignore("c", "x/**\n");
    for file in [
      "a/one.log",
      "a/keep.log",
      "a/build/f",
      "a/tmp/f",
      "a/SKILL.md",
      "ab/one.md",
      "ab/two.tmp",
      "a[b]/two.md",
      "c/x/y",
      "c/x.md",
      "d/one.tmp",
      "d/a/two.md",
    ] {
      write(&root.join(file));
    }
    let mut matcher = IgnoreMatcher::new();
    matcher.add_rules(root, root);
    let mut ignored = Vec::new();
    let mut sent = Vec::new();
    for sub in ["a", "a[b]", "ab", "c", "c/x", "d", "d/a"] {
      let dir = root.join(sub);
      matcher.add_rules(&dir, root);
      let entries: Vec<(String, bool)> = read_entries_sorted(&dir)
        .into_iter()
        .filter(|entry| !entry.name.starts_with('.'))
        .map(|entry| (path_relative(root, &entry.path), classify(&entry.path).0))
        .collect();
      let every: Vec<IgnoreEntry<'_>> = entries
        .iter()
        .map(|(path, is_dir)| IgnoreEntry {
          path,
          is_dir: *is_dir,
        })
        .collect();
      let answers = matcher.ignored(&entries);
      assert_eq!(
        answers,
        expect_core(Entry::Glob, glob::ignored(&matcher.rules, &every)),
        "{sub}"
      );
      ignored.extend(
        entries
          .iter()
          .zip(answers)
          .filter(|(_, ignored)| *ignored)
          .map(|((path, _), _)| path.clone()),
      );
      sent.push((sub, matcher.deciding(&entries).len(), matcher.rules.len()));
    }
    assert_eq!(
      ignored,
      [
        "a/build",
        "a/one.log",
        "a/tmp",
        "ab/one.md",
        "ab/two.tmp",
        "c/x/y",
        "d/a",
        "d/one.tmp",
      ]
    );
    assert_eq!(
      sent,
      [
        ("a", 6, 6),
        ("a[b]", 3, 7),
        ("ab", 3, 7),
        ("c", 4, 8),
        ("c/x", 4, 8),
        ("d", 3, 8),
        ("d/a", 3, 8),
      ]
    );
  }
}
