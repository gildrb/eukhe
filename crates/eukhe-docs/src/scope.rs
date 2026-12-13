//! Authored search targets: `;`-separated roots resolved against the caller's
//! working directory, glob splitting, and workspace-relative display paths.
//!
//! Ported from omp `crates/envd/src/tool_search.rs` and
//! `crates/tools/src/read/selector.rs`.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

/// Trims whitespace and one pair of surrounding double quotes.
pub(crate) fn normalize_path_input(input: &str) -> &str {
    let trimmed = input.trim();
    if trimmed.len() > 1 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

/// Splits `input` on top-level `;`, leaving `;` inside `{...}` and after `\`
/// in place.
pub(crate) fn split_top_level_semicolons(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut brace_depth = 0_u32;
    let mut start = 0;
    let mut escaped = false;
    for (index, character) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '{' => brace_depth = brace_depth.saturating_add(1),
            '}' => brace_depth = brace_depth.saturating_sub(1),
            ';' if brace_depth == 0 => {
                parts.push(&input[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

/// Offset of the first segment with glob syntax in a slash-separated input.
pub(crate) fn glob_start(input: &str) -> Option<usize> {
    let metachar = input.find(['*', '?', '[', '{'])?;
    Some(input[..metachar].rfind('/').map_or(0, |slash| slash + 1))
}

/// Resolve a search target. A missing component is a skipped input; other
/// filesystem failures stop the search.
pub(crate) fn search_target(
    root: &Path,
    input: &str,
) -> io::Result<Option<(PathBuf, fs::Metadata)>> {
    let path = root.join(input);
    match fs::metadata(&path) {
        Ok(metadata) => Ok(Some((path, metadata))),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::InvalidInput
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The name prefix of every temporary file of a document write: `temp()`
/// of `bend/doc_commit.bend` (laws `commit_sweep_removes_free_temp` and
/// `commit_sweep_keeps_unprefixed` pin the swept names to
/// `.eukhe-tmp-<digest>-`). Grep's and glob's
/// walks test it on every entry, too often to ask the core each time.
const TEMP_PREFIX: &str = ".eukhe-tmp-";

/// Whether `name` is a temporary file of a document write: grep and glob
/// hide these names.
pub(crate) fn is_eukhe_temp(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().starts_with(TEMP_PREFIX.as_bytes())
}

/// `path` relative to `root` with `/` separators; a path outside `root` stays
/// absolute.
pub(crate) fn workspace_relative(root: &Path, path: &Path) -> io::Result<String> {
    let Ok(relative) = path.strip_prefix(root) else {
        return Ok(path.to_string_lossy().replace('\\', "/"));
    };
    let mut normalized = String::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(component) => {
                if !normalized.is_empty() {
                    normalized.push('/');
                }
                normalized.push_str(&component.to_string_lossy());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "path is outside the workspace",
                ));
            }
        }
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_semicolons_split_outside_braces_and_escapes() {
        assert_eq!(
            split_top_level_semicolons("src/{one;two}.rs; tests/**/*.rs"),
            ["src/{one;two}.rs", " tests/**/*.rs"]
        );
        assert_eq!(split_top_level_semicolons(r"src/a\;b.rs"), [r"src/a\;b.rs"]);
    }

    #[test]
    fn quoted_inputs_lose_one_quote_pair() {
        assert_eq!(
            [
                normalize_path_input(r#" "a b" "#),
                normalize_path_input("\""),
                normalize_path_input(" src ")
            ],
            ["a b", "\"", "src"]
        );
    }

    #[test]
    fn display_paths_are_relative_inside_the_root_and_absolute_outside() {
        let root = Path::new("/work");
        assert_eq!(
            [
                workspace_relative(root, Path::new("/work/src/a.rs")).unwrap(),
                workspace_relative(root, Path::new("/elsewhere/b.rs")).unwrap(),
            ],
            ["src/a.rs", "/elsewhere/b.rs"]
        );
    }
}
