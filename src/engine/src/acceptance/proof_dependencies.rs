use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::super::workspace::{regular_file, MAX_FILES};

fn relative(dir: &Path, name: &str) -> io::Result<PathBuf> {
  let mut path = dir.to_path_buf();
  for part in Path::new(name).components() {
    match part {
      Component::CurDir => (),
      Component::Normal(name) => path.push(name),
      Component::ParentDir if path.pop() => (),
      _ => return Err(io::Error::other(format!("outside workspace: {name}"))),
    }
  }
  Ok(path)
}

fn read(path: &Path) -> io::Result<String> {
  const MAX_LAW_BYTES: u64 = 4 << 20;
  let mut text = String::new();
  regular_file(path)?
    .take(MAX_LAW_BYTES + 1)
    .read_to_string(&mut text)?;
  if text.len() as u64 > MAX_LAW_BYTES {
    return Err(io::Error::other(format!(
      "{} exceeds {MAX_LAW_BYTES} bytes; split the file before checking laws",
      path.display()
    )));
  }
  Ok(text)
}

#[derive(Default)]
struct Source {
  law: bool,
  imports: Vec<PathBuf>,
}

fn source(dir: &Path, text: &str) -> io::Result<Source> {
  let mut source = Source::default();
  for line in text.lines() {
    let mut words = line
      .split('#')
      .next()
      .unwrap_or_default()
      .split_whitespace();
    match words.next() {
      Some("law") => source.law |= words.next().is_some(),
      Some("import") => match words.next() {
        Some("Base") => (),
        Some(name) => source.imports.push(relative(dir, name)?),
        None => return Err(io::Error::other("missing Bend import path")),
      },
      _ => (),
    }
  }
  Ok(source)
}

#[derive(Default, serde::Deserialize)]
struct Classification {
  #[serde(default)]
  code: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Freeze<'a> {
  #[serde(default, borrow)]
  files: HashMap<String, &'a str>,
}

#[derive(serde::Deserialize)]
struct Lock<'a> {
  #[serde(default)]
  classify: Classification,
  #[serde(default, borrow)]
  laws: HashMap<String, &'a str>,
  #[serde(default, borrow)]
  spec: HashMap<String, &'a str>,
  #[serde(default, borrow)]
  freeze: Option<Freeze<'a>>,
}

fn locked_inputs(
  root: &Path,
  dir: &Path,
  protect: &mut BTreeSet<PathBuf>,
  code: &mut Vec<ignore::gitignore::Gitignore>,
) -> io::Result<()> {
  let text = read(&root.join(dir).join("LAWS.lock"))?;
  if text.trim().is_empty() {
    return Ok(());
  }
  let lock: Lock<'_> = serde_json::from_str(&text)?;
  if let Some(freeze) = lock.freeze {
    for file in freeze.files.keys() {
      protect.insert(relative(dir, file)?);
    }
  }
  for key in lock.spec.keys().chain(lock.laws.keys()) {
    let file = key.split_once("::").map_or(key.as_str(), |(file, _)| file);
    protect.insert(relative(dir, file)?);
  }
  if !lock.classify.code.is_empty() {
    let mut builder = ignore::gitignore::GitignoreBuilder::new(dir);
    for glob in lock.classify.code {
      builder.add_line(None, &glob).map_err(io::Error::other)?;
    }
    code.push(builder.build().map_err(io::Error::other)?);
  }
  Ok(())
}

fn utf8(path: PathBuf) -> io::Result<String> {
  path
    .into_os_string()
    .into_string()
    .map_err(|_| io::Error::other("non-UTF-8 proof path"))
}

fn dependencies<'a>(
  sources: &'a HashMap<PathBuf, Source>,
  mut pending: Vec<&'a PathBuf>,
  visited: &mut HashSet<&'a PathBuf>,
) -> io::Result<bool> {
  let mut found = false;
  while let Some(path) = pending.pop() {
    if !visited.insert(path) {
      continue;
    }
    let module = sources.get(path).ok_or_else(|| {
      io::Error::other(format!(
        "missing or inaccessible Bend input: {}",
        path.display()
      ))
    })?;
    found |= module.law;
    pending.extend(&module.imports);
  }
  Ok(found)
}

pub(super) fn manifest(root: &Path, entry: &str) -> io::Result<(String, Vec<String>)> {
  let entry = relative(Path::new(""), entry)?;
  let mut code = Vec::new();
  let mut sources = HashMap::new();
  let mut protect = BTreeSet::new();
  let mut dirs = vec![PathBuf::new()];
  while let Some(dir) = dirs.pop() {
    for item in std::fs::read_dir(root.join(&dir))? {
      let item = item?;
      let name = item.file_name();
      let path = dir.join(&name);
      let kind = item.file_type()?;
      if kind.is_dir() {
        if !name.as_encoded_bytes().starts_with(b".") && name != "target" && name != "node_modules"
        {
          dirs.push(path);
        }
      } else if name == "LAWS.lock" {
        locked_inputs(root, &dir, &mut protect, &mut code)?;
        protect.insert(path);
      } else if path.extension().is_some_and(|ext| ext == "bend") {
        if sources.len() >= MAX_FILES {
          return Err(io::Error::other(
            "too many Bend files; narrow the workspace",
          ));
        }
        let module = source(&dir, &read(&item.path())?)?;
        if module.law || name == "LAWS.bend" || dir.iter().any(|d| d == "laws" || d == "spec") {
          protect.insert(path.clone());
        }
        sources.insert(path, module);
      }
    }
  }

  let mut visited = HashSet::new();
  if !dependencies(&sources, vec![&entry], &mut visited)? {
    return Err(io::Error::other("proof entry reaches no `law` block"));
  }
  let independent = sources
    .keys()
    .filter(|path| protect.contains(*path))
    .collect();
  dependencies(&sources, independent, &mut visited)?;
  for path in visited {
    let implementation = code
      .iter()
      .any(|rules| path.starts_with(rules.path()) && rules.matched(path, false).is_ignore())
      || (!protect.contains(path.as_path())
        && path != &entry
        && sources
          .get(path)
          .is_none_or(|module| module.imports.is_empty()));
    if path == &entry || !implementation {
      protect.insert(path.clone());
    }
  }
  let protect = protect
    .into_iter()
    .map(|path| {
      if !sources.contains_key(&path) && path.file_name().is_none_or(|name| name != "LAWS.lock") {
        regular_file(&root.join(&path)).map_err(|error| {
          io::Error::new(
            error.kind(),
            format!("missing locked input: {}: {error}", path.display()),
          )
        })?;
      }
      utf8(path)
    })
    .collect::<io::Result<_>>()?;
  let entry = utf8(entry)?;
  let command_path = if entry.starts_with('-')
    || !entry
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
  {
    format!("'./{}'", entry.replace('\'', "'\\''"))
  } else {
    entry
  };
  Ok((command_path, protect))
}
