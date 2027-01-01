use super::BlockKind;
use crate::render::hyperlinks::OSC8_CLOSE;
use crate::render::style::Style;
use crate::{Line, Span};

pub(super) struct WrapOutput<'a> {
  output: &'a mut Vec<Line>,
  current: Line,
  continuation: Option<String>,
  pub(super) has_content: bool,
}

impl<'a> WrapOutput<'a> {
  pub(super) fn render(output: &'a mut Vec<Line>) -> Self {
    Self {
      output,
      current: Vec::new(),
      continuation: None,
      has_content: false,
    }
  }

  pub(super) fn push(&mut self, text: &str, style: Style) {
    self.has_content = true;
    self.current.push(Span::styled(text.to_owned(), style));
  }

  pub(super) fn finish_row(&mut self, trim: bool) {
    if trim {
      while self
        .current
        .last()
        .is_some_and(|span| span.content.trim().is_empty())
      {
        self.current.pop();
      }
    }
    if let Some(first) = self.current.first_mut() {
      if let Some(open) = self.continuation.take() {
        first.content.insert_str(0, &open);
      }
    }
    let last_link = self.current.iter().rev().find_map(|span| {
      let start = span.content.rfind("\x1b]8;;")?;
      let tail = &span.content[start..];
      Some(&tail[..crate::render::width::escape_len(tail)?])
    });
    if let Some(open) = last_link.filter(|seq| !matches!(*seq, OSC8_CLOSE | "\x1b]8;;\x07")) {
      self.continuation = Some(open.to_owned());
      if let Some(last) = self.current.last_mut() {
        last.content.push_str(OSC8_CLOSE);
      }
    }
    self.output.push(std::mem::take(&mut self.current));
    self.has_content = false;
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Following {
  Separated,
  List,
  Adjacent,
}

pub(super) fn blank_after(current: &BlockKind, following: Following) -> bool {
  match current {
    BlockKind::Quote | BlockKind::Hr => false,
    BlockKind::Paragraph | BlockKind::List { .. } => following == Following::Adjacent,
    BlockKind::Heading | BlockKind::Code { .. } | BlockKind::Table { .. } => {
      following != Following::Separated
    }
  }
}
