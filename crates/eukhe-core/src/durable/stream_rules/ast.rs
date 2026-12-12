//! Feed only the proposed source to the optional structural matcher. Run
//! outside the workspace so project language plugins are never loaded.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context;

fn executable() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("ast-grep"))
        .find(|path| path.is_file() && crate::platform::perms::is_executable(path))
}

pub(super) fn available() -> bool {
    executable().is_some()
}

fn language(path: &str) -> Option<&'static str> {
    Some(match Path::new(path).extension()?.to_str()? {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" | "pyi" => "python",
        "rb" => "ruby",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "cs" => "csharp",
        "sh" | "bash" => "bash",
        "lua" => "lua",
        "php" => "php",
        "html" => "html",
        "css" => "css",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "scala" => "scala",
        "ex" | "exs" => "elixir",
        "dart" => "dart",
        "hs" => "haskell",
        _ => return None,
    })
}

pub(super) fn matches(pattern: &str, path: &str, source: &str) -> bool {
    let Some(lang) = language(path) else {
        return false;
    };
    match check(pattern, lang, source) {
        Ok(hit) => hit,
        Err(error) => {
            tracing::warn!(%error, lang, "cannot evaluate structural rule");
            false
        }
    }
}

fn check(pattern: &str, lang: &str, source: &str) -> anyhow::Result<bool> {
    let program = executable().ok_or_else(|| anyhow::anyhow!("ast-grep not found in PATH"))?;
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
