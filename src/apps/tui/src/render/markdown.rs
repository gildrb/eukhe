mod geometry;
mod inline;
#[cfg(test)]
mod tests;

pub use inline::render_inline;

use crate::render::style::{Modifier, Style};
use crate::render::width::str_width;
use crate::{Line, Span};

#[derive(Debug, Clone)]
pub struct MarkdownStyle {
  pub body: Style,
  pub heading: Style,
  pub link: Style,
  pub link_url: Style,
  pub code: Style,
  pub code_block: Style,
  pub code_block_border: Style,
  pub quote: Style,
  pub quote_border: Style,
  pub hr: Style,
  pub list_bullet: Style,
  pub bold: Modifier,
  pub italic: Modifier,
  pub strikethrough: Modifier,
  pub code_block_indent: String,
  pub(crate) syntax: Option<crate::transcript::tool_card::highlight::SyntaxPalette>,
}

impl Default for MarkdownStyle {
  fn default() -> Self {
    Self::from_theme(&crate::preferences::theme::Theme::builtin(
      eukhe_theme::DEFAULT_THEME_NAME,
      crate::preferences::theme::ColorMode::TrueColor,
    ))
  }
}

impl MarkdownStyle {
  #[must_use]
  pub fn from_theme(theme: &crate::preferences::theme::Theme) -> Self {
    use crate::preferences::theme::ThemeColor as C;
    Self {
      body: theme.fg_style(C::MdBody),
      heading: theme.fg_style(C::MdHeading),
      link: theme.fg_style(C::MdLink),
      link_url: theme.fg_style(C::MdLinkUrl),
      code: theme.fg_style(C::MdCode),
      code_block: theme.fg_style(C::MdCodeBlock),
      code_block_border: theme.fg_style(C::MdCodeBlockBorder),
      quote: theme.fg_style(C::MdQuote),
      quote_border: theme.fg_style(C::MdQuoteBorder),
      hr: theme.fg_style(C::MdHr),
      list_bullet: theme.fg_style(C::MdListBullet),
      bold: Modifier::empty(),
      italic: Modifier::empty(),
      strikethrough: Modifier::empty(),
      code_block_indent: "  ".to_string(),
      syntax: Some(crate::transcript::tool_card::highlight::SyntaxPalette::from_theme(theme)),
    }
  }
}

#[must_use]
pub fn render_markdown(text: &str, width: usize, style: &MarkdownStyle) -> Vec<Line> {
  render_markdown_tagged(text, width, style, "", &mut MarkdownBlockCache::default())
}

pub fn render_markdown_tagged(
  text: &str,
  width: usize,
  style: &MarkdownStyle,
  style_tag: &str,
  cache: &mut MarkdownBlockCache,
) -> Vec<Line> {
  let content_width = width.max(1);
  if text.trim().is_empty() {
    return Vec::new();
  }
  let normalized = text.replace('\t', "   ");
  let mut lines: Vec<Line> = Vec::new();
  let blocks = parse_blocks(&normalized);
  for (i, block) in blocks.iter().enumerate() {
    let next = blocks.get(i + 1);
    if block.sep_blank {
      lines.push(Vec::new());
    }
    let Some(next) = next else {
      render_block(block, content_width, style, &mut lines);
      break;
    };
    let following = if next.sep_blank {
      geometry::Following::Separated
    } else if matches!(next.kind, BlockKind::List { .. }) {
      geometry::Following::List
    } else {
      geometry::Following::Adjacent
    };
    let key = BlockKey {
      style_tag: style_tag.to_owned(),
      width: content_width,
      kind: block.kind.clone(),
      lines: block.lines.clone(),
      following,
    };
    let rendered = cache.0.entry(key).or_insert_with(|| {
      let mut rows = Vec::new();
      render_block(block, content_width, style, &mut rows);
      if geometry::blank_after(&block.kind, following) {
        rows.push(Vec::new());
      }
      rows.shrink_to_fit();
      rows
    });
    lines.extend_from_slice(rendered);
  }
  lines
}

#[derive(Default)]
pub struct MarkdownBlockCache(std::collections::HashMap<BlockKey, Vec<Line>>);

#[derive(PartialEq, Eq, Hash)]
struct BlockKey {
  style_tag: String,
  width: usize,
  kind: BlockKind,
  lines: Vec<String>,
  following: geometry::Following,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum BlockKind {
  Heading,
  Paragraph,
  Code {
    lang: Option<String>,
  },
  List {
    start: Option<usize>,
  },
  Quote,
  Hr,
  Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
  },
}

#[derive(Debug, Clone)]
struct Block {
  kind: BlockKind,
  sep_blank: bool,
  lines: Vec<String>,
}

fn parse_blocks(text: &str) -> Vec<Block> {
  let mut blocks = Vec::new();
  let src_lines: Vec<&str> = text.lines().collect();
  let mut i = 0usize;
  while i < src_lines.len() {
    let line = src_lines[i];
    let trimmed = line.trim();
    if trimmed.is_empty() {
      i += 1;
      continue;
    }
    let sep_blank = i > 0 && src_lines[i - 1].trim().is_empty();
    if let Some(fence) = trimmed.strip_prefix("```") {
      let lang = (!fence.is_empty()).then(|| fence.trim().to_owned());
      let mut code = Vec::new();
      i += 1;
      while i < src_lines.len() && !src_lines[i].trim().starts_with("```") {
        code.push(src_lines[i].to_string());
        i += 1;
      }
      i += 1;
      blocks.push(Block {
        kind: BlockKind::Code { lang },
        sep_blank,
        lines: code,
      });
      continue;
    }
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes > 0 && trimmed.len() > hashes && trimmed.as_bytes()[hashes] == b' ' {
      blocks.push(Block {
        kind: BlockKind::Heading,
        sep_blank,
        lines: vec![trimmed[hashes + 1..].to_string()],
      });
      i += 1;
      continue;
    }
    if is_hr(trimmed) {
      blocks.push(Block {
        kind: BlockKind::Hr,
        sep_blank,
        lines: Vec::new(),
      });
      i += 1;
      continue;
    }
    if let Some(q) = trimmed.strip_prefix('>') {
      let mut qlines = vec![q.trim_start().to_string()];
      i += 1;
      while i < src_lines.len() && src_lines[i].trim().starts_with('>') {
        qlines.push(
          src_lines[i]
            .trim()
            .trim_start_matches('>')
            .trim_start()
            .to_string(),
        );
        i += 1;
      }
      blocks.push(Block {
        kind: BlockKind::Quote,
        sep_blank,
        lines: qlines,
      });
      continue;
    }
    if let Some((start, body)) = list_marker(trimmed) {
      let mut items = Vec::new();
      let mut item = body.to_owned();
      i += 1;
      while i < src_lines.len() {
        let l = src_lines[i];
        let t = l.trim();
        if t.is_empty() {
          break;
        }
        if let Some((_, body)) = list_marker(t) {
          items.push(std::mem::replace(&mut item, body.to_owned()));
          i += 1;
        } else if l.starts_with("  ") || l.starts_with('\t') {
          item.push(' ');
          item.push_str(t);
          i += 1;
        } else {
          break;
        }
      }
      items.push(item);
      blocks.push(Block {
        kind: BlockKind::List { start },
        sep_blank,
        lines: items,
      });
      continue;
    }
    if crate::render::markdown_table::is_table_start(trimmed, src_lines.get(i + 1)) {
      let table = crate::render::markdown_table::parse_table_block(&src_lines, &mut i);
      blocks.push(Block {
        kind: BlockKind::Table {
          header: table.header,
          rows: table.rows,
        },
        sep_blank,
        lines: table.raw,
      });
      continue;
    }
    let mut para_lines = vec![trimmed.to_string()];
    let mut last_raw = line;
    i += 1;
    while i < src_lines.len() {
      let l = src_lines[i];
      let t = l.trim();
      if t.is_empty()
        || t.starts_with("```")
        || t.starts_with('>')
        || t.starts_with('#')
        || list_marker(t).is_some()
        || is_hr(t)
        || crate::render::markdown_table::is_table_start(t, src_lines.get(i + 1))
      {
        break;
      }
      para_lines.push(t.to_string());
      last_raw = l;
      i += 1;
    }
    let last = para_lines.last_mut().expect("paragraph has a line");
    last.push_str(&last_raw[last_raw.trim_end().len()..]);
    blocks.push(Block {
      kind: BlockKind::Paragraph,
      sep_blank,
      lines: para_lines,
    });
  }
  blocks
}

pub(crate) fn is_hr(t: &str) -> bool {
  let mut marks = t.bytes().filter(|&b| b != b' ');
  marks.clone().nth(2).is_some() && marks.all(|b| matches!(b, b'-' | b'*' | b'_'))
}

pub(crate) fn list_marker(t: &str) -> Option<(Option<usize>, &str)> {
  if let Some(body) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
    return Some((None, body));
  }
  let digits = t.bytes().take_while(u8::is_ascii_digit).count();
  let body = t[digits..].strip_prefix(". ")?;
  Some((Some(t[..digits].parse().ok()?), body))
}

fn is_highlighted_lang(lang: &str) -> bool {
  ["python", "py", "gyp", "ipython"]
    .iter()
    .any(|name| lang.eq_ignore_ascii_case(name))
}

fn highlighted_code_lines(
  block: &Block,
  lang: Option<&str>,
  style: &MarkdownStyle,
) -> Option<Vec<Line>> {
  let palette = style.syntax.as_ref()?;
  if !lang.is_some_and(is_highlighted_lang) {
    return None;
  }
  Some(crate::transcript::tool_card::highlight::highlight_python(
    &block.lines.join("\n"),
    palette,
  ))
}

fn code_rows(block: &Block, lang: Option<&str>, style: &MarkdownStyle) -> Vec<Line> {
  let indent = style.code_block_indent.as_str();
  if block.lines.is_empty() {
    return vec![vec![Span::raw(indent)]];
  }
  let lines = highlighted_code_lines(block, lang, style).unwrap_or_else(|| {
    block
      .lines
      .iter()
      .map(|line| vec![Span::styled(line.clone(), style.code_block)])
      .collect()
  });
  lines
    .into_iter()
    .map(|line| {
      let mut row: Line = vec![Span::raw(indent)];
      row.extend(line);
      row
    })
    .collect()
}

fn heading_spans(text: &str, style: &MarkdownStyle) -> Vec<Span> {
  let (mut spans, url_slots) = inline::render_inline_with_url_slots(text, style);
  let mut url_slot = 0;
  for (i, s) in spans.iter_mut().enumerate() {
    if url_slots.get(url_slot) == Some(&i) {
      url_slot += 1;
      continue;
    }
    let underlined = s.style.add_modifier.contains(Modifier::UNDERLINED);
    s.style = style.heading;
    if underlined {
      s.style = s.style.add_modifier(Modifier::UNDERLINED);
    }
  }
  spans
}

fn render_block(block: &Block, width: usize, style: &MarkdownStyle, out: &mut Vec<Line>) {
  match &block.kind {
    BlockKind::Heading => {
      let spans = heading_spans(&block.lines[0], style);
      wrap_spans(&spans, width, style.heading, out);
    }
    BlockKind::Paragraph => {
      for text in &block.lines {
        let spans = render_inline(text, style);
        wrap_spans(&spans, width, style.body, out);
      }
    }
    BlockKind::Code { lang } => {
      for row in code_rows(block, lang.as_deref(), style) {
        wrap_spans(&row, width, style.code_block, out);
      }
    }
    BlockKind::List { start } => {
      for (i, item) in block.lines.iter().enumerate() {
        let bullet = start.map_or_else(|| "- ".to_owned(), |n| format!("{}. ", n + i));
        let spans = render_inline(item, style);
        wrap_list_item(&bullet, &spans, width, style, out);
      }
    }
    BlockKind::Quote => {
      for line in &block.lines {
        let mut spans = render_inline(line, style);
        for span in &mut spans {
          span.style = style.quote.patch(span.style);
        }
        wrap_quote(&spans, width, style, out);
      }
    }
    BlockKind::Hr => {
      let bar: String = crate::render::glyphs::RULE.repeat(width.max(1));
      out.push(vec![Span::styled(bar, style.hr)]);
    }
    BlockKind::Table { header, rows } => {
      crate::render::markdown_table::render_table(header, rows, &block.lines, width, style, out);
    }
  }
}

pub fn wrap_spans(spans: &[Span], width: usize, base: Style, out: &mut Vec<Line>) {
  let _ = base;
  wrap_spans_into(spans, width, &mut geometry::WrapOutput::render(out));
}

fn wrap_spans_into(spans: &[Span], width: usize, out: &mut geometry::WrapOutput<'_>) {
  if width == 0 || crate::render::width::line_width(spans) <= width {
    for span in spans {
      out.push(&span.content, span.style);
    }
    out.finish_row(/*trim*/ false);
    return;
  }
  let mut tokens: Vec<(String, Style)> = Vec::new();
  for span in spans {
    let mut rest = span.content.as_str();
    while !rest.is_empty() {
      let gap = rest.starts_with(' ');
      let end = rest.find(|c| (c == ' ') != gap).unwrap_or(rest.len());
      let (part, tail) = rest.split_at(end);
      if let Some((previous, _)) = tokens.last_mut().filter(|(s, _)| gap && s.starts_with(' ')) {
        previous.push_str(part);
      } else {
        tokens.push((part.to_owned(), span.style));
      }
      rest = tail;
    }
  }

  let mut col = 0usize;
  for (text, style) in tokens {
    let w = str_width(&text);
    if col + w > width && out.has_content {
      out.finish_row(/*trim*/ true);
      col = 0;
      if text.trim().is_empty() {
        continue;
      }
    }
    let mut rest: &str = text.as_str();
    let mut rest_width = w;
    loop {
      if rest_width + col <= width {
        rest_width = str_width(rest);
        if rest_width + col <= width {
          break;
        }
      }
      let mut tw = 0usize;
      let mut taken = 0usize;
      while taken < rest.len() {
        if let Some(len) = crate::render::width::escape_len(&rest[taken..]) {
          taken += len;
          continue;
        }
        let c = rest[taken..].chars().next().expect("char at boundary");
        let cw = crate::render::width::char_width(c);
        if tw + cw + col > width {
          break;
        }
        tw += cw;
        taken += c.len_utf8();
      }
      if taken == 0 {
        break;
      }
      out.push(&rest[..taken], style);
      out.finish_row(/*trim*/ false);
      col = 0;
      rest = &rest[taken..];
      rest_width -= tw;
    }
    col += str_width(rest);
    out.push(rest, style);
  }
  out.finish_row(/*trim*/ false);
}

fn wrap_list_item(
  bullet: &str,
  spans: &[Span],
  width: usize,
  style: &MarkdownStyle,
  out: &mut Vec<Line>,
) {
  let bullet_width = str_width(bullet);
  let content_width = width.saturating_sub(bullet_width).max(1);
  let mut wrapped: Vec<Line> = Vec::new();
  wrap_spans(spans, content_width, style.body, &mut wrapped);
  for (i, mut line) in wrapped.into_iter().enumerate() {
    let prefix = if i == 0 {
      Span::styled(bullet, style.list_bullet)
    } else {
      Span::styled(" ".repeat(bullet_width), style.body)
    };
    line.insert(0, prefix);
    out.push(line);
  }
}

fn wrap_quote(spans: &[Span], width: usize, style: &MarkdownStyle, out: &mut Vec<Line>) {
  let quote_width = width.saturating_sub(2).max(1);
  let mut wrapped: Vec<Line> = Vec::new();
  wrap_spans(spans, quote_width, style.quote, &mut wrapped);
  for line in wrapped {
    let mut l = vec![Span::styled(
      format!("{} ", crate::render::glyphs::BAR),
      style.quote_border,
    )];
    l.extend(line);
    out.push(l);
  }
}
