#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Anchor {
  pub(crate) line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cursor {
  Bof,
  Eof,
  BeforeAnchor(Anchor),
  AfterAnchor(Anchor),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParsedRange {
  pub(crate) start: Anchor,
  pub(crate) end: Anchor,
}

impl ParsedRange {
  pub(super) fn deletes(self, line_num: u32) -> impl Iterator<Item = Edit> {
    (self.start.line..=self.end.line).map(move |line| Edit::Delete {
      anchor: Anchor { line },
      line_num,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PasteTarget {
  Gap { cursor: Cursor },
  Span { range: ParsedRange },
}

impl PasteTarget {
  pub(super) fn expand(
    self,
    rows: impl IntoIterator<Item = String>,
    line_num: u32,
  ) -> impl Iterator<Item = Edit> {
    let (cursor, span) = match self {
      Self::Gap { cursor } => (cursor, None),
      Self::Span { range } => (Cursor::BeforeAnchor(range.start), Some(range)),
    };
    let inserts = rows.into_iter().map(move |text| Edit::Insert {
      cursor,
      text,
      line_num,
      replacement: span.is_some(),
    });
    inserts.chain(
      span
        .into_iter()
        .flat_map(move |range| range.deletes(line_num)),
    )
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Edit {
  Insert {
    cursor: Cursor,
    text: String,
    line_num: u32,
    replacement: bool,
  },
  Delete {
    anchor: Anchor,
    line_num: u32,
  },
  Cut {
    range: ParsedRange,
    register: Option<String>,
    line_num: u32,
  },
  Paste {
    at: PasteTarget,
    register: Option<String>,
    line_num: u32,
  },
  Block {
    anchor: Anchor,
    line_num: u32,
  },
}

pub(super) fn anchor_lines(edits: &[Edit]) -> impl Iterator<Item = u32> + '_ {
  edits
    .iter()
    .filter_map(|edit| {
      let anchor = match edit {
        Edit::Delete { anchor, .. } | Edit::Block { anchor, .. } => anchor,
        Edit::Cut { range, .. }
        | Edit::Paste {
          at: PasteTarget::Span { range },
          ..
        } => return Some(range.start.line..=range.end.line),
        Edit::Paste {
          at: PasteTarget::Gap { cursor },
          ..
        }
        | Edit::Insert { cursor, .. } => match cursor {
          Cursor::BeforeAnchor(anchor) | Cursor::AfterAnchor(anchor) => anchor,
          Cursor::Bof | Cursor::Eof => return None,
        },
      };
      Some(anchor.line..=anchor.line)
    })
    .flatten()
}

impl Edit {
  pub(crate) const fn line_num(&self) -> u32 {
    {
      let (Self::Insert { line_num, .. }
      | Self::Delete { line_num, .. }
      | Self::Cut { line_num, .. }
      | Self::Paste { line_num, .. }
      | Self::Block { line_num, .. }) = self;
      *line_num
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileOp {
  Rem,
  Move { dest: String },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Landing {
  #[default]
  Fresh,
  Already,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ApplyResult {
  pub(crate) text: String,
  pub(crate) first_changed_line: Option<u32>,
  pub(crate) warnings: Vec<String>,
  pub(crate) origins: Vec<Option<usize>>,
  pub(crate) landing: Landing,
}
