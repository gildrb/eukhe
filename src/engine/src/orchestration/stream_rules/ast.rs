use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context;

fn executable() -> Option<PathBuf> {
  std::env::split_paths(&std::env::var_os("PATH")?)
    .filter(|dir| dir.is_absolute())
    .map(|dir| dir.join("ast-grep"))
    .find(|path| path.is_file() && eukhe_platform::perms::is_executable(path))
}

pub(super) fn available() -> bool {
  executable().is_some()
}

/// Each ast-grep language and the file extensions it parses.
const LANGUAGES: &[(&str, &[&str])] = &[
  ("rust", &["rs"]),
  ("typescript", &["ts", "mts", "cts"]),
  ("tsx", &["tsx"]),
  ("javascript", &["js", "jsx", "mjs", "cjs"]),
  ("python", &["py", "pyi"]),
  ("ruby", &["rb"]),
  ("java", &["java"]),
  ("kotlin", &["kt", "kts"]),
  ("swift", &["swift"]),
  ("go", &["go"]),
  ("c", &["c", "h"]),
  ("cpp", &["cc", "cpp", "cxx", "hpp"]),
  ("csharp", &["cs"]),
  ("bash", &["sh", "bash"]),
  ("lua", &["lua"]),
  ("php", &["php"]),
  ("html", &["html"]),
  ("css", &["css"]),
  ("json", &["json"]),
  ("yaml", &["yaml", "yml"]),
  ("scala", &["scala"]),
  ("elixir", &["ex", "exs"]),
  ("dart", &["dart"]),
  ("haskell", &["hs"]),
];

pub(crate) fn language(path: &str) -> Option<&'static str> {
  let extension = Path::new(path)
    .extension()
    .and_then(|extension| extension.to_str())?;
  LANGUAGES
    .iter()
    .find(|(_, extensions)| extensions.contains(&extension))
    .map(|(language, _)| *language)
}

pub(super) fn matches(pattern: &str, path: &str, source: &str) -> bool {
  let Some(lang) = language(path) else {
    return false;
  };
  check(pattern, lang, source).unwrap_or_else(|error| {
    tracing::warn!(%error, lang, "cannot evaluate structural rule");
    false
  })
}

fn check(pattern: &str, lang: &str, source: &str) -> anyhow::Result<bool> {
  let Some(program) = executable() else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "ast-grep not found in PATH"
    )));
  };
  let mut child = Command::new(program)
    .current_dir("/")
    .args(["run", "--stdin", "--lang", lang, "--strictness", "smart"])
    .arg(format!("--pattern={pattern}"))
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()?;
  let written = child
    .stdin
    .take()
    .context("missing ast-grep stdin")?
    .write_all(source.as_bytes());
  let status = child.wait()?;
  written?;
  match status.code() {
    Some(0) => Ok(true),
    Some(1) => Ok(false),
    _ => anyhow::bail!("ast-grep failed: {status}"),
  }
}
