use super::python::preview_python_code;
#[cfg(test)]
use super::python::{preview_ipython_code, python_statement_lines};
use super::shapes::PreviewShape;
use crate::render::text_shapes::{first_of, TextShape};

const DESCRIPTOR_MAX_WIDTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodePreviewLanguage {
  Bash,
  Python,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodePreview {
  pub language: CodePreviewLanguage,
  pub text: String,
}

impl CodePreview {
  fn bash(text: impl Into<String>) -> Self {
    CodePreview {
      language: CodePreviewLanguage::Bash,
      text: text.into(),
    }
  }

  pub(crate) fn python(text: impl Into<String>) -> Self {
    CodePreview {
      language: CodePreviewLanguage::Python,
      text: text.into(),
    }
  }
}

fn is_js_whitespace(ch: char) -> bool {
  matches!(
    ch,
    '\u{09}'
      ..='\u{0D}'
        | ' '
        | '\u{00A0}'
        | '\u{1680}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{202F}'
        | '\u{205F}'
        | '\u{3000}'
        | '\u{FEFF}'
  ) || ('\u{2000}'..='\u{200A}').contains(&ch)
}

pub(crate) fn js_trim(text: &str) -> &str {
  text.trim_matches(is_js_whitespace)
}

pub(crate) fn js_trim_end(s: &str) -> &str {
  s.trim_end_matches(is_js_whitespace)
}

fn utf16_len(s: &str) -> usize {
  s.chars().map(char::len_utf16).sum()
}

fn utf16_slice_prefix(s: &str, n: usize) -> String {
  let mut units = 0usize;
  for (idx, ch) in s.char_indices() {
    if units + ch.len_utf16() > n {
      return s[..idx].to_string();
    }
    units += ch.len_utf16();
  }
  s.to_string()
}

pub(crate) fn collapse_whitespace(text: &str) -> String {
  PreviewShape::WhitespaceRun.replace_all(text, " ")
}

fn truncate_descriptor(text: &str) -> String {
  if utf16_len(text) <= DESCRIPTOR_MAX_WIDTH {
    return text.to_string();
  }
  let ellipsis = crate::render::glyphs::ELLIPSIS;
  let cut = utf16_slice_prefix(text, DESCRIPTOR_MAX_WIDTH - ellipsis.len());
  format!("{}{ellipsis}", js_trim_end(&cut))
}

pub(crate) fn redact_noise(text: &str) -> String {
  let step1 = PreviewShape::Blob.replace_all(text, "<blob>");
  let step2 = PreviewShape::SecretQuoted.replace_all(&step1, "$1=<redacted>");
  let step3 = PreviewShape::SecretBare.replace_all(&step2, "$1=<redacted>");
  let step4 = PreviewShape::Authorization.replace_all(&step3, "$1<redacted>");
  let step5 = PreviewShape::SkKey.replace_all(&step4, "$1<redacted>$1");
  let clipped = format!("$1{}$1", crate::render::glyphs::ELLIPSIS);
  PreviewShape::LongString.replace_all(&step5, &clipped)
}

pub(crate) fn descriptor(text: &str) -> String {
  truncate_descriptor(js_trim(&collapse_whitespace(&redact_noise(text))))
}

fn shell_line<'a>(source: &mut &'a str) -> (&'a str, std::borrow::Cow<'a, str>) {
  let input = *source;
  let mut quote = None;
  let mut escaped = false;
  let mut mask: std::borrow::Cow<'_, str> = std::borrow::Cow::Borrowed(input);
  let mut end = input.len();
  let mut next = end;
  for (i, ch) in input.char_indices() {
    if escaped {
      escaped = false;
    } else if ch == '\\' && quote != Some('\'') {
      escaped = true;
    } else if let Some(open) = quote {
      if ch == open {
        quote = None;
      }
    } else if matches!(ch, '\'' | '"' | '`') {
      quote = Some(ch);
    } else if ch == '\n' {
      end = i;
      next = i + 1;
      break;
    } else if ch == '#' && (i == 0 || input[..i].ends_with([' ', '\t', ';', '&', '|'])) {
      end = i;
      next = input[i..].find('\n').map_or(input.len(), |n| i + n + 1);
      break;
    } else {
      continue;
    }
    if matches!(ch, '&' | ';' | '<' | '>' | '|') {
      if matches!(mask, std::borrow::Cow::Borrowed(_)) {
        mask = std::borrow::Cow::Owned(input[..i].to_owned());
      }
      let out = mask.to_mut();
      out.push_str(&input[out.len()..i]);
      out.push('_');
    }
  }
  *source = &input[next..];
  match &mut mask {
    std::borrow::Cow::Owned(out) => out.push_str(&input[out.len()..end]),
    std::borrow::Cow::Borrowed(slice) => *slice = &input[..end],
  }
  (&input[..end], mask)
}

pub(crate) fn is_skippable_bash_line(line: &str) -> bool {
  let trimmed = js_trim(line);
  trimmed.is_empty()
    || first_of(
      &[
        PreviewShape::Comment,
        PreviewShape::SetLine,
        PreviewShape::EnvLine,
      ],
      trimmed,
    )
    .is_some()
}

fn strip_prefixes(line: &str) -> &str {
  let line = PreviewShape::Magic
    .find(line)
    .map_or(line, |m| &line[m.end()..]);
  let line = js_trim(line);
  PreviewShape::CdPrefix
    .find(line)
    .map_or(line, |m| &line[m.end()..])
}

pub(crate) fn path_tail(path: &str) -> String {
  PreviewShape::DotSlash.replace(path, "")
}

fn heredoc_body<'a>(source: &mut &'a str, delimiter: &str, tabs: bool) -> &'a str {
  let input = *source;
  while !source.is_empty() {
    let start = input.len() - source.len();
    let (line, rest) = (*source).split_once('\n').unwrap_or((*source, ""));
    *source = rest;
    let line = line.trim_end_matches('\r');
    if (if tabs {
      line.trim_start_matches('\t')
    } else {
      line
    }) == delimiter
    {
      return &input[..start];
    }
  }
  input
}

fn preview_heredoc(line: &str, body: &str) -> Option<CodePreview> {
  let (runner, capture) = first_of(
    &[
      PreviewShape::PythonRun,
      PreviewShape::ShellRun,
      PreviewShape::NodeRun,
    ],
    line,
  )?;
  if capture.get(0)?.len() != capture.end() {
    return None;
  }
  let (args, _) = line[capture.end()..].split_once("<<")?;
  if !matches!(args.trim(), "" | "-") {
    return None;
  }
  match runner {
    PreviewShape::PythonRun => Some(preview_python_code(body)),
    PreviewShape::ShellRun => Some(preview_bash_command(body)),
    PreviewShape::NodeRun => Some(CodePreview::bash(descriptor(&format!("node: {body}")))),
    _ => None,
  }
}

pub fn preview_bash_command(mut command: &str) -> CodePreview {
  let mut first = None;
  let mut nested = None;
  while !command.is_empty() {
    let (raw, syntax) = shell_line(&mut command);
    let line = strip_prefixes(&syntax);
    for part in PreviewShape::ChainSeparator.split(line) {
      let part = js_trim(part);
      if is_skippable_bash_line(part) {
        continue;
      }
      let start = part.as_ptr().addr() - syntax.as_ptr().addr();
      let original = &raw[start..start + part.len()];
      if part.contains('>')
        || PreviewShape::Mutation
          .find(part)
          .is_some_and(|m| m.start() == 0)
      {
        return CodePreview::bash(descriptor(original));
      }
      if let Some(capture) = PreviewShape::Heredoc.captures(part) {
        let start = capture.end() - capture.get(0).map_or(0, str::len);
        if let Some(delimiter) = capture.get(1).filter(|_| !part[..start].ends_with('<')) {
          let tabs = capture.get(0).is_some_and(|m| m.starts_with("<<-"));
          let body = heredoc_body(&mut command, delimiter, tabs);
          if nested.is_none() {
            nested = preview_heredoc(part, body).filter(|p| !p.text.is_empty());
          }
        }
      }
      first.get_or_insert(original);
    }
  }
  nested.unwrap_or_else(|| CodePreview::bash(first.map_or_else(String::new, descriptor)))
}

#[cfg(test)]
mod tests;
