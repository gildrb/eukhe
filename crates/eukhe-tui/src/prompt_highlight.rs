use crate::style::{Modifier, Style};
use crate::text_shapes::TextShape;
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};
use eukhe_types::slash_commands::{parse_slash_command, SlashCommandRegistry};

/// One highlighted argument token (TS `ArgTokenSpan`): a half-open char
/// range over its source text plus the token's theme color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgTokenSpan {
  /// First char of the token.
  pub start: usize,
  /// One past the token's last char.
  pub end: usize,
  /// `success` for `@`-tokens, `mdLink` for flags (TS `tokenColor`).
  pub color: ThemeColor,
}

/// The argument-token shapes. The discriminant is the global shape id (110
/// plus the index in `bend/arg_token_shapes.bend` `table`;
/// `laws/arg_token_shapes.bend`); above each, the regex it replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ArgTokenShape {
  /// TS `ARG_TOKEN_PATTERN`:
  /// `@"[^"\n]*"|@(?:\\[^\s\x1b]|[^\s\x1b|])+|--[A-Za-z0-9][A-Za-z0-9-]*`
  Plain = 110,
  /// TS `ARG_TOKEN_PATTERN_WITH_SEPARATOR`, for a command line that takes
  /// arguments (a bare `--` end-of-options separator also highlights):
  /// `@"[^"\n]*"|@(?:\\[^\s\x1b]|[^\s\x1b|])+|--[A-Za-z0-9][A-Za-z0-9-]*|--(?=\s|$)`
  WithSeparator = 111,
}

impl TextShape for ArgTokenShape {
  fn id(self) -> u32 {
    self as u32
  }
}

/// TS `tokenColor`: `@`-tokens are `success`, flags are `mdLink`.
fn token_color(token: &str) -> ThemeColor {
  if token.starts_with('@') {
    ThemeColor::Success
  } else {
    ThemeColor::MdLink
  }
}

/// TS `hasTokenBoundary`: a token must start at index 0 or after whitespace.
fn has_token_boundary(text: &str, byte_start: usize) -> bool {
  byte_start == 0
    || text[..byte_start]
      .chars()
      .next_back()
      .is_some_and(char::is_whitespace)
}

fn byte_at_char(text: &str, char_index: usize) -> usize {
  text
    .char_indices()
    .nth(char_index)
    .map_or(text.len(), |(byte, _)| byte)
}

/// Slice by char range (half-open).
pub(crate) fn char_slice(text: &str, start: usize, end: usize) -> &str {
  &text[byte_at_char(text, start)..byte_at_char(text, end)]
}

/// A stretch of a text the argument-token shapes are asked about: where
/// it starts in the text (in bytes and in chars) and its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TokenWindow<'t> {
  byte: usize,
  char: usize,
  text: &'t str,
}

/// The stretches of `text` an argument token can lie in: of each line, the
/// rest from its first `@` or `--` on. Every option of the token shapes
/// opens with `@` or `--` and reads no line feed (`laws/arg_token_shapes.bend`
/// R1, R2), none looks behind its start, and the separator's lookahead finds
/// white space at a line feed as it finds the end at a stretch end, so the
/// left-to-right fits of the whole text are those of these stretches in
/// turn. The core reads only them: a long pasted prompt costs core work
/// only on the lines that can hold a token, not on every char it holds.
fn token_windows(text: &str) -> Vec<TokenWindow<'_>> {
  let mut windows = Vec::new();
  let (mut byte, mut char) = (0, 0);
  for line in text.split('\n') {
    if let Some(lead) = [line.find('@'), line.find("--")]
      .into_iter()
      .flatten()
      .min()
    {
      windows.push(TokenWindow {
        byte: byte + lead,
        char: char + line[..lead].chars().count(),
        text: &line[lead..],
      });
    }
    byte += line.len() + 1;
    char += line.chars().count() + 1;
  }
  windows
}

/// TS `findArgTokens`: the token spans of `text` at or after `from_index`,
/// each needing a whitespace boundary before it. Char offsets.
pub fn find_arg_tokens(
  text: &str,
  from_index: usize,
  include_bare_separator: bool,
) -> Vec<ArgTokenSpan> {
  let shape = if include_bare_separator {
    ArgTokenShape::WithSeparator
  } else {
    ArgTokenShape::Plain
  };
  let mut spans = Vec::new();
  for window in token_windows(text) {
    for (start, end) in shape.char_spans(window.text) {
      if window.char + start < from_index
        || !has_token_boundary(text, window.byte + byte_at_char(window.text, start))
      {
        continue;
      }
      spans.push(ArgTokenSpan {
        start: window.char + start,
        end: window.char + end,
        color: token_color(char_slice(window.text, start, end)),
      });
    }
  }
  spans
}

/// TS `styleArgumentTokens`: `text` styled `base` color with its argument
/// tokens in their own colors. Char-offset `from_index` skips tokens that
/// start before it.
pub fn style_argument_tokens(
  theme: &Theme,
  text: &str,
  base: ThemeColor,
  from_index: usize,
  include_bare_separator: bool,
) -> Line {
  let mut line = Vec::new();
  let mut offset = 0usize;
  for token in find_arg_tokens(text, from_index, include_bare_separator) {
    if token.start > offset {
      line.push(theme.fg(base, char_slice(text, offset, token.start)));
    }
    line.push(theme.fg(token.color, char_slice(text, token.start, token.end)));
    offset = token.end;
  }
  if offset < text.chars().count() {
    line.push(theme.fg(base, char_slice(text, offset, text.chars().count())));
  }
  line
}

/// TS `styleQueuedMessagePreview`: the strip preview styling. Plain messages
/// render dim with argument tokens colored; a message led by a recognized
/// builtin slash command renders its `/name` segment in accent and the rest
/// dim (argument tokens still colored). `label` is the lane label the
/// preview starts with.
///
/// The TS recognition check also admits daemon-registered connection
/// commands; the Rust strip recognizes builtin commands (aliases included).
pub fn style_queued_message_preview(theme: &Theme, message: &str, label: &str) -> Line {
  let registry = SlashCommandRegistry::builtin_cached();
  let preview = format!("{label}: {message}");
  // TS `isLeadingSlashCommand`: a leading `/name` naming a known command.
  let leading = parse_slash_command(message).filter(|(name, _)| registry.is_builtin(name));
  let Some((name, _)) = leading else {
    return style_argument_tokens(theme, &preview, ThemeColor::Dim, 0, false);
  };
  let mut line = Vec::new();
  // The lane-label prefix is dim; the styled message follows it.
  let prefix_end = preview.chars().count() - message.chars().count();
  if prefix_end > 0 {
    line.push(theme.fg(ThemeColor::Dim, char_slice(&preview, 0, prefix_end)));
  }
  // TS `styleSlashCommandText`: accent on `/` plus the typed name; a bare
  // `--` separator highlights only for argument-taking commands.
  let command_end = name.chars().count() + 1;
  line.push(theme.fg(ThemeColor::Accent, char_slice(message, 0, command_end)));
  let include_bare_separator = registry.takes_argument(&name);
  line.extend(style_argument_tokens(
    theme,
    char_slice(message, command_end, message.chars().count()),
    ThemeColor::Dim,
    0,
    include_bare_separator,
  ));
  line
}

/// TS `parseSlashCommand` (core/slash-commands.ts): the leading `/name` of
/// a submitted line -- the slash at char 0, the name a non-empty
/// non-whitespace run, the arguments the trimmed rest.
pub fn leading_slash_command(text: &str) -> Option<(&str, &str)> {
  let rest = text.strip_prefix('/')?;
  let name_end = rest
    .char_indices()
    .find(|(_, c)| c.is_whitespace())
    .map_or(rest.len(), |(index, _)| index);
  if name_end == 0 {
    return None;
  }
  Some((&rest[..name_end], rest[name_end..].trim()))
}

/// TS `UserMessageComponent`'s mask span: the accent command segment of a
/// transcript user row -- its length (the leading `/name` when it names a
/// recognized builtin command, else 0) and whether the argument-token scan
/// admits a bare `--` separator. The TS recognition predicate also admits
/// daemon-registered connection commands; this client recognizes builtins
/// (the same reduction the queued-strip preview makes).
pub fn user_message_command_span(text: &str) -> (usize, bool) {
  let registry = SlashCommandRegistry::builtin_cached();
  let Some((name, _)) = leading_slash_command(text) else {
    return (0, false);
  };
  if !registry.is_builtin(name) {
    return (0, false);
  }
  (name.chars().count() + 1, registry.takes_argument(name))
}

/// One color span of the session-command echo row, in source char offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceSpan {
  /// First char of the span.
  pub start: usize,
  /// One past the span's last char.
  pub end: usize,
  /// The span's theme color.
  pub color: ThemeColor,
}

/// TS `styleSlashCommandText`: the echo row's color spans -- the accent
/// command segment (the leading `/name`, or the whole text when the row is
/// not a slash command) plus the argument tokens after it. The command
/// segment accents for any leading `/name`, recognized or not; a bare `--`
/// separator highlights only for argument-taking commands.
pub fn slash_command_source_spans(text: &str) -> Vec<SourceSpan> {
  let registry = SlashCommandRegistry::builtin_cached();
  match leading_slash_command(text) {
    Some((name, _)) => {
      let command_end = name.chars().count() + 1;
      let mut spans = vec![SourceSpan {
        start: 0,
        end: command_end,
        color: ThemeColor::Accent,
      }];
      let include_bare_separator = registry.takes_argument(name);
      for token in find_arg_tokens(text, command_end, include_bare_separator) {
        spans.push(SourceSpan {
          start: token.start,
          end: token.end,
          color: token.color,
        });
      }
      spans
    }
    None => vec![SourceSpan {
      start: 0,
      end: text.chars().count(),
      color: ThemeColor::Accent,
    }],
  }
}

/// The TS `PromptTokenMask` base char: each masked grapheme gets its own
/// private-use base char, so restoring is a lookup, not positional.
const MASK_BASE_START: u32 = 0xE000;
const MASK_CAPACITY: usize = 0xF8FF - 0xE000 + 1;
/// The mask's extra-width char: one per column beyond the first of a wide
/// grapheme's placeholder.
const MASK_EXTRA_WIDTH: char = '\u{FF9E}';

fn is_mask_base(c: char) -> bool {
  ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// TS `PromptTokenMask`: the markdown-layout mask over a user row's accent
/// command segment and argument tokens. Each token grapheme is replaced by
/// a same-width private-use placeholder, so the markdown renderer lays the
/// row out exactly as it would the plain text, and [`Self::restore_line`]
/// re-colors the placeholders after the render. Sources holding literal
/// mask-range characters (or more masked graphemes than the placeholder
/// alphabet holds) mask nothing and render plain.
#[derive(Debug, Clone)]
pub struct PromptTokenMask {
  /// The masked text to feed the markdown renderer.
  pub text: String,
  /// The masked graphemes, indexed by placeholder: (segment, color).
  graphemes: Vec<(String, ThemeColor)>,
}

impl PromptTokenMask {
  /// TS `PromptTokenMask` constructor: tabs expand to three spaces (a
  /// masked raw tab would restore into a three-column layout), the
  /// command segment `[0, command_end)` masks in accent, the argument
  /// tokens at or after `command_end` mask in their own colors.
  pub fn new(source: &str, command_end: usize, include_bare_separator: bool) -> Self {
    use unicode_segmentation::UnicodeSegmentation;
    let source = source.replace('\t', "   ");
    let mut mask = PromptTokenMask {
      text: source.clone(),
      graphemes: Vec::new(),
    };
    // Literal mask-range characters would alias generated placeholders.
    if source
      .chars()
      .any(|c| is_mask_base(c) || c == MASK_EXTRA_WIDTH)
    {
      return mask;
    }
    let mut tokens: Vec<(usize, usize, ThemeColor)> = Vec::new();
    if command_end > 0 {
      tokens.push((0, command_end, ThemeColor::Accent));
    }
    for token in find_arg_tokens(&source, command_end, include_bare_separator) {
      tokens.push((token.start, token.end, token.color));
    }
    let total = source.chars().count();
    let mut text = String::new();
    let mut cursor = 0usize;
    for (start, end, color) in tokens {
      text.push_str(char_slice(&source, cursor, start));
      let token_text = char_slice(&source, start, end);
      for segment in token_text.graphemes(true) {
        let width = crate::width::str_width(segment);
        if width == 0 {
          // Zero-width graphemes stay literal: invisible either
          // way, and the restored text stays exact.
          text.push_str(segment);
          continue;
        }
        if mask.graphemes.len() == MASK_CAPACITY {
          return PromptTokenMask {
            text: source,
            graphemes: Vec::new(),
          };
        }
        let base = char::from_u32(MASK_BASE_START + mask.graphemes.len() as u32)
          .expect("private-use range start is a char");
        text.push(base);
        text.push_str(&MASK_EXTRA_WIDTH.to_string().repeat(width - 1));
        mask.graphemes.push((segment.to_string(), color));
      }
      cursor = end;
    }
    text.push_str(char_slice(&source, cursor, total));
    mask.text = text;
    mask
  }

  fn grapheme_at(&self, base: char) -> Option<&(String, ThemeColor)> {
    let index = base as u32 - MASK_BASE_START;
    self.graphemes.get(index as usize)
  }

  /// TS `restoreLine`: replace each placeholder in a rendered line with
  /// its grapheme in the token's color; every other char keeps the span's
  /// own styling. Contiguous placeholders of one color restore as one
  /// run (TS merges same-color runs), so a whole token renders as a
  /// single styled span. Literal mask-range characters from an unmasked
  /// source stay untouched.
  pub fn restore_line(&self, theme: &Theme, line: &Line) -> Line {
    // Contiguous same-style runs merge (TS merges same-color runs).
    let push = |out: &mut Line, content: &str, style: Style| {
      if let Some(last) = out.last_mut() {
        if last.style == style {
          last.content.push_str(content);
          return;
        }
      }
      out.push(Span::styled(content.to_string(), style));
    };
    let mut out: Line = Vec::new();
    for span in line {
      let mut plain = String::new();
      let mut chars = span.content.chars().peekable();
      while let Some(c) = chars.next() {
        if !is_mask_base(c) {
          plain.push(c);
          continue;
        }
        let mut extras = String::new();
        while chars.peek() == Some(&MASK_EXTRA_WIDTH) {
          extras.push(chars.next().expect("peeked char"));
        }
        let Some((segment, color)) = self.grapheme_at(c) else {
          plain.push(c);
          plain.push_str(&extras);
          continue;
        };
        if !plain.is_empty() {
          push(&mut out, &std::mem::take(&mut plain), span.style);
        }
        push(&mut out, segment, span.style.patch(theme.fg_style(*color)));
      }
      if !plain.is_empty() {
        push(&mut out, &plain, span.style);
      }
    }
    out
  }
}

/// TS `COMMAND_TOKEN_PATTERN` (`/^(\s*)\/(\S+)/`): the leading `/name` run
/// of an editor line. Char offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandToken {
  /// First char of the `/` (after the leading whitespace).
  pub start: usize,
  /// One past the name run's last char.
  pub end: usize,
  /// The typed name (the non-whitespace run after the `/`).
  pub name: String,
}

/// Match a [`CommandToken`] at the start of `line` (TS
/// `COMMAND_TOKEN_PATTERN.exec`); `None` when the line does not open with
/// (optional whitespace and) a `/name` run.
pub fn command_token(line: &str) -> Option<CommandToken> {
  let leading = line.chars().take_while(|c| c.is_whitespace()).count();
  let mut rest = line.chars().skip(leading);
  if rest.next()? != '/' {
    return None;
  }
  let name: String = rest.take_while(|c| !c.is_whitespace()).collect();
  if name.is_empty() {
    return None;
  }
  Some(CommandToken {
    start: leading,
    end: leading + 1 + name.chars().count(),
    name,
  })
}

/// The highlight ranges of one laid-out editor chunk (TS
/// `ArgTokenHighlighter.highlightLine` + `CustomEditor.styleCommandToken`):
/// the source line's argument tokens clipped to the chunk, plus -- when the
/// chunk is the first layout line and opens with a recognized builtin
/// command (aliases included; TS accents argument-taking commands only --
/// the operator's 2026-09-29 divergence) the cursor does not sit inside --
/// the command token in accent. Char offsets over the chunk, in order.
pub fn editor_chunk_highlights(
  chunk: &str,
  line_spans: &[ArgTokenSpan],
  source_start: usize,
  command: Option<&CommandToken>,
  cursor_col: Option<usize>,
) -> Vec<(usize, usize, ThemeColor)> {
  let chunk_chars = chunk.chars().count();
  let range_end = source_start + chunk_chars;
  let mut out = Vec::new();
  for span in line_spans {
    if span.end <= source_start {
      continue;
    }
    if span.start >= range_end {
      break;
    }
    out.push((
      span.start.max(source_start) - source_start,
      span.end.min(range_end) - source_start,
      span.color,
    ));
  }
  if let Some(command) = command {
    if SlashCommandRegistry::builtin_cached().is_builtin(&command.name)
      && cursor_col.is_none_or(|cursor| cursor >= command.end)
    {
      out.push((command.start, command.end, ThemeColor::Accent));
    }
  }
  out
}

/// The visible text spans of one editor chunk: highlight-colored runs with
/// the cursor cell reverse-video. The reversed cell carries the highlight
/// color under it (TS `highlightLine` re-wraps the cursor splice inside the
/// token color); the appended end-of-line cursor cell stays default, like
/// the TS `\x1b[7m \x1b[27m` splice beyond the last token.
pub fn editor_text_spans(
  theme: &Theme,
  chunk: &str,
  highlights: &[(usize, usize, ThemeColor)],
  selection: Option<(usize, usize)>,
  cursor_col: Option<usize>,
  bg: Style,
) -> Vec<Span> {
  let chars: Vec<char> = chunk.chars().collect();
  let len = chars.len();
  let selection = selection.filter(|(start, end)| *start < *end && *start < len);
  let mut boundaries = vec![0usize, len];
  for (start, end, _) in highlights {
    boundaries.push(*start);
    boundaries.push(*end);
  }
  if let Some((start, end)) = selection {
    boundaries.push(start.min(len));
    boundaries.push(end.min(len));
  }
  let cursor_on_chunk = cursor_col.filter(|cursor| *cursor <= len);
  if let Some(cursor) = cursor_on_chunk {
    boundaries.push(cursor);
    if cursor < len {
      boundaries.push(cursor + 1);
    }
  }
  boundaries.sort_unstable();
  boundaries.dedup();
  let mut out = Vec::new();
  for pair in boundaries.windows(2) {
    let (start, end) = (pair[0], pair[1]);
    if start >= end {
      continue;
    }
    let mut style = bg;
    if let Some((_, _, color)) = highlights
      .iter()
      .find(|(s, e, _)| *s <= start && start < *e)
    {
      style = bg.patch(theme.fg_style(*color));
    }
    if selection.is_some_and(|(s, e)| s <= start && start < e) {
      style = style.add_modifier(Modifier::REVERSED);
    }
    // The cursor covers exactly the one char under it.
    if cursor_on_chunk == Some(start) && end == start + 1 {
      style = style.add_modifier(Modifier::REVERSED);
    }
    out.push(Span::styled(
      chars[start..end].iter().collect::<String>(),
      style,
    ));
  }
  if cursor_on_chunk == Some(len) {
    out.push(Span::styled(
      " ".to_string(),
      bg.add_modifier(Modifier::REVERSED),
    ));
  }
  out
}

#[cfg(test)]
#[path = "prompt_highlight_tests.rs"]
mod tests;
