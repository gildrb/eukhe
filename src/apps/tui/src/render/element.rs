use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::style::Style;
use crate::render::width::{line_width, str_width, truncate_line, wrap_line};
use crate::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ink {
  Plain,
  Role(ThemeColor),
  Content(Style),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
  Queued,
  Running,
  Done,
  Error,
  Aborted,
}

pub(crate) const STATUS_MARK_WIDTH: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Inline {
  Run { text: String, ink: Ink },
  Status { status: Status },
}

impl Inline {
  pub(crate) fn plain(text: impl Into<String>) -> Self {
    Inline::Run {
      text: text.into(),
      ink: Ink::Plain,
    }
  }

  pub(crate) fn role(text: impl Into<String>, role: ThemeColor) -> Self {
    Inline::Run {
      text: text.into(),
      ink: Ink::Role(role),
    }
  }
}

impl From<Span> for Inline {
  fn from(span: Span) -> Self {
    Inline::Run {
      text: span.content,
      ink: Ink::Content(span.style),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fit {
  Keep,
  Ellipsis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Element {
  Text {
    inlines: Vec<Inline>,
    fit: Fit,
  },
  Row {
    gutter: Vec<Inline>,
    body: Vec<Inline>,
  },
  Column(Vec<Element>),
  Inset {
    left: usize,
    child: Box<Element>,
  },
}

impl Element {
  pub(crate) fn blank() -> Self {
    Element::Text {
      inlines: Vec::new(),
      fit: Fit::Keep,
    }
  }

  pub(crate) fn text(fit: Fit, inlines: Vec<Inline>) -> Self {
    Element::Text { inlines, fit }
  }

  pub(crate) fn line(line: Line) -> Self {
    Element::Text {
      inlines: line.into_iter().map(Inline::from).collect(),
      fit: Fit::Keep,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tick(pub(crate) usize);

pub(crate) fn render(element: &Element, theme: &Theme, width: usize, tick: Tick) -> Vec<Line> {
  let mut rows = Vec::new();
  Painter { theme, tick }.paint(element, width, &mut rows);
  rows
}

struct Painter<'a> {
  theme: &'a Theme,
  tick: Tick,
}

impl Painter<'_> {
  fn paint(&self, element: &Element, width: usize, rows: &mut Vec<Line>) {
    match element {
      Element::Text { inlines, fit } => {
        let line = self.line(inlines);
        match fit {
          Fit::Keep => rows.push(line),
          Fit::Ellipsis => {
            rows.push(truncate_line(&line, width, crate::render::glyphs::ELLIPSIS));
          }
        }
      }
      Element::Row { gutter, body } => {
        let gutter = self.line(gutter);
        let indent = line_width(&gutter);
        let wrapped = wrap_line(&self.line(body), width.saturating_sub(indent).max(1));
        for (index, mut row) in wrapped.into_iter().enumerate() {
          let mut line = if index == 0 {
            gutter.clone()
          } else {
            vec![Span::raw(" ".repeat(indent))]
          };
          line.append(&mut row);
          rows.push(line);
        }
      }
      Element::Column(children) => {
        for child in children {
          self.paint(child, width, rows);
        }
      }
      Element::Inset { left, child } => {
        let mut inner = Vec::new();
        self.paint(child, width.saturating_sub(*left).max(1), &mut inner);
        for mut row in inner {
          let mut line = vec![Span::raw(" ".repeat(*left))];
          line.append(&mut row);
          rows.push(truncate_line(&line, width, ""));
        }
      }
    }
  }

  fn line(&self, inlines: &[Inline]) -> Line {
    inlines
      .iter()
      .map(|inline| match inline {
        Inline::Run { text, ink } => Span::styled(text.clone(), self.ink(*ink)),
        Inline::Status { status } => self.status(*status),
      })
      .collect()
  }

  fn ink(&self, ink: Ink) -> Style {
    match ink {
      Ink::Plain => Style::default(),
      Ink::Role(role) => self.theme.fg_style(role),
      Ink::Content(style) => style,
    }
  }

  fn status(&self, status: Status) -> Span {
    let (icon, role) = match status {
      Status::Queued => (crate::render::glyphs::DOT_OFF, ThemeColor::Muted),
      Status::Running => (
        crate::transcript::chat::working_icon_frame(self.tick.0),
        ThemeColor::BashMode,
      ),
      Status::Done => (crate::render::glyphs::OK, ThemeColor::Success),
      Status::Error => (crate::render::glyphs::FAIL, ThemeColor::Error),
      Status::Aborted => (crate::render::glyphs::FAIL, ThemeColor::Warning),
    };
    let mut mark = icon.to_string();
    while str_width(&mark) < STATUS_MARK_WIDTH {
      mark.push(' ');
    }
    Span::styled(mark, self.theme.fg_style(role))
  }
}

#[cfg(test)]
mod tests;
