use std::path::Path;

use unicode_normalization::UnicodeNormalization;

fn is_unicode_space(ch: char) -> bool {
  matches!(ch, '\u{00A0}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
    || ('\u{2000}'..='\u{200A}').contains(&ch)
}

fn normalize_unicode_spaces(s: &str) -> String {
  s.chars()
    .map(|ch| if is_unicode_space(ch) { ' ' } else { ch })
    .collect()
}

fn try_macos_screenshot_path(file_path: &str) -> String {
  let mut out = String::with_capacity(file_path.len());
  let chars: Vec<char> = file_path.chars().collect();
  let mut i = 0;
  while i < chars.len() {
    if chars[i] == ' '
      && i + 3 < chars.len()
      && (chars[i + 1] == 'A' || chars[i + 1] == 'a' || chars[i + 1] == 'P' || chars[i + 1] == 'p')
      && (chars[i + 2] == 'M' || chars[i + 2] == 'm')
      && chars[i + 3] == '.'
    {
      out.push('\u{202F}');
      out.push(chars[i + 1].to_ascii_uppercase());
      out.push('M');
      out.push('.');
      i += 4;
    } else {
      out.push(chars[i]);
      i += 1;
    }
  }
  out
}

fn try_nfd_variant(file_path: &str) -> String {
  file_path.chars().nfd().collect()
}

fn try_curly_quote_variant(file_path: &str) -> String {
  file_path.replace('\'', "\u{2019}")
}

fn file_exists(file_path: &str) -> bool {
  Path::new(file_path).exists()
}

fn normalize_at_prefix(file_path: &str) -> &str {
  file_path.strip_prefix('@').unwrap_or(file_path)
}

fn expand_path(file_path: &str) -> String {
  let home = eukhe_types::platform::home_dir().map(|home| home.to_string_lossy().into_owned());
  expand_path_platform(file_path, home.as_deref())
}

fn expand_path_platform(file_path: &str, home: Option<&str>) -> String {
  let normalized = normalize_unicode_spaces(normalize_at_prefix(file_path));
  let Some(home) = home else { return normalized };
  if normalized == "~" {
    return home.to_string();
  }
  if let Some(rest) = normalized.strip_prefix("~/") {
    return posix_join(home, rest);
  }
  normalized
}

fn normalize_path_segments<'a>(parts: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
  let mut segments = Vec::new();
  for part in parts {
    for segment in part.split('/') {
      match segment {
        "" | "." => {}
        ".." => {
          segments.pop();
        }
        other => segments.push(other),
      }
    }
  }
  segments
}

fn posix_join(a: &str, b: &str) -> String {
  let segments = normalize_path_segments([a, b]);
  let mut joined = segments.join("/");
  if a.starts_with('/') {
    joined.insert(0, '/');
  }
  if joined.is_empty() {
    joined.push('.');
  }
  joined
}

fn node_path_resolve(base: &str, path: &str) -> String {
  let cwd;
  let cwd_path;
  let segments = if path.starts_with('/') {
    normalize_path_segments([path])
  } else if base.starts_with('/') {
    normalize_path_segments([base, path])
  } else {
    cwd = std::env::current_dir().unwrap_or_default();
    cwd_path = cwd.to_string_lossy();
    normalize_path_segments([cwd_path.as_ref(), base, path])
  };
  let mut joined = segments.join("/");
  joined.insert(0, '/');
  joined
}

fn resolve_to_cwd(file_path: &str, cwd: &str) -> String {
  let expanded = expand_path(file_path);
  if expanded.starts_with('/') {
    return expanded;
  }
  node_path_resolve(cwd, &expanded)
}

#[must_use]
pub fn resolve_read_path(file_path: &str, cwd: &str) -> String {
  let resolved = resolve_to_cwd(file_path, cwd);

  if file_exists(&resolved) {
    return resolved;
  }

  let am_pm_variant = try_macos_screenshot_path(&resolved);
  if am_pm_variant != resolved && file_exists(&am_pm_variant) {
    return am_pm_variant;
  }

  let nfd_variant = try_nfd_variant(&resolved);
  if nfd_variant != resolved && file_exists(&nfd_variant) {
    return nfd_variant;
  }

  let curly_variant = try_curly_quote_variant(&resolved);
  if curly_variant != resolved && file_exists(&curly_variant) {
    return curly_variant;
  }

  let nfd_curly_variant = try_curly_quote_variant(&nfd_variant);
  if nfd_curly_variant != resolved && file_exists(&nfd_curly_variant) {
    return nfd_curly_variant;
  }

  resolved
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn expand_tilde() {
    assert_eq!(expand_path_platform("~", Some("/home/u")), "/home/u");
    assert_eq!(
      expand_path_platform("~/sub/x", Some("/home/u")),
      "/home/u/sub/x"
    );
    assert_eq!(expand_path_platform("/abs", Some("/home/u")), "/abs");
    assert_eq!(expand_path_platform("rel", Some("/home/u")), "rel");
    assert_eq!(
      expand_path_platform("~/\u{00A0}x", Some("/home/u")),
      "/home/u/ x"
    );
  }

  #[test]
  fn strips_at_prefix() {
    assert_eq!(expand_path_platform("@~/f", Some("/h")), "/h/f");
  }

  #[test]
  fn resolve_relative() {
    assert_eq!(resolve_to_cwd("a/b", "/cwd"), "/cwd/a/b");
    assert_eq!(resolve_to_cwd("../a", "/cwd/sub"), "/cwd/a");
    assert_eq!(resolve_to_cwd("/abs/x", "/cwd"), "/abs/x");
  }

  #[test]
  fn node_resolve_matches_node_semantics() {
    assert_eq!(node_path_resolve("/a/b", "c/../d"), "/a/b/d");
    assert_eq!(node_path_resolve("/a/b", "/x"), "/x");
    assert_eq!(node_path_resolve("/a/b", "./x"), "/a/b/x");
    assert_eq!(node_path_resolve("/a/b", "../x"), "/a/x");
    assert_eq!(node_path_resolve("/a/b", "..//x"), "/a/x");
  }
}
