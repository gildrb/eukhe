use std::fmt::{self, Write as _};

pub(crate) fn with_notices(mut rendered: String, notices: &[Notice]) -> String {
  for notice in notices {
    if !rendered.is_empty() {
      rendered.push('\n');
    }
    let _infallible = write!(rendered, "{notice}");
  }
  rendered
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
  Info,
  Warn,
}

impl Severity {
  const fn as_str(self) -> &'static str {
    match self {
      Self::Info => "info",
      Self::Warn => "warn",
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeKind {
  Pagination,
  RangeOutOfBounds,
  LimitReached,
  Timeout,
  MissingPaths,
  Skipped,
  PartialScan,
  NotEditable,
}

impl NoticeKind {
  const fn as_str(self) -> &'static str {
    match self {
      Self::Pagination => "pagination",
      Self::RangeOutOfBounds => "range_out_of_bounds",
      Self::LimitReached => "limit_reached",
      Self::Timeout => "timeout",
      Self::MissingPaths => "missing_paths",
      Self::Skipped => "skipped",
      Self::PartialScan => "partial_scan",
      Self::NotEditable => "not_editable",
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unit {
  Files,
  Lines,
  Entries,
}

impl Unit {
  const fn as_str(self) -> &'static str {
    match self {
      Self::Files => "files",
      Self::Lines => "lines",
      Self::Entries => "entries",
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Omitted {
  pub count: u64,
  pub unit: Unit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notice {
  pub severity: Severity,
  pub kind: NoticeKind,
  pub text: String,
  pub continuation: Option<String>,
  pub omitted: Option<Omitted>,
}

impl Notice {
  pub(crate) fn missing_paths(paths: &[String]) -> Option<Self> {
    (!paths.is_empty()).then(|| Self::warn(NoticeKind::MissingPaths, paths.join(", ")))
  }

  pub(crate) fn info(kind: NoticeKind, text: String) -> Self {
    Self {
      severity: Severity::Info,
      kind,
      text,
      continuation: None,
      omitted: None,
    }
  }

  pub(crate) fn warn(kind: NoticeKind, text: String) -> Self {
    Self {
      severity: Severity::Warn,
      ..Self::info(kind, text)
    }
  }
}

pub(crate) const NOTICE_EXAMPLES: usize = 3;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Tally {
  pub(crate) count: u64,
  pub(crate) examples: Vec<String>,
}

impl Tally {
  pub(crate) fn add(&mut self, example: impl FnOnce() -> String) {
    self.count = self.count.saturating_add(1);
    if self.examples.len() < NOTICE_EXAMPLES {
      self.examples.push(example());
    }
  }

  pub(crate) fn absorb(&mut self, other: Self) {
    self.count = self.count.saturating_add(other.count);
    let room = NOTICE_EXAMPLES.saturating_sub(self.examples.len());
    self.examples.extend(other.examples.into_iter().take(room));
  }

  pub(crate) fn warning(&self, kind: NoticeKind, what: impl fmt::Display) -> Option<Notice> {
    if self.count == 0 {
      return None;
    }
    let named = u64::try_from(self.examples.len()).unwrap_or(u64::MAX);
    let more = if self.count > named { ", ..." } else { "" };
    Some(Notice::warn(
      kind,
      format!("{} {what}: {}{more}", self.count, self.examples.join(", ")),
    ))
  }
}

impl fmt::Display for Notice {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      formatter,
      "<diag severity=\"{}\" kind=\"{}\"",
      self.severity.as_str(),
      self.kind.as_str()
    )?;
    if let Some(continuation) = &self.continuation {
      write!(formatter, " continuation=\"{continuation}\"")?;
    }
    if let Some(omitted) = self.omitted {
      write!(
        formatter,
        " omitted=\"{} {}\"",
        omitted.count,
        omitted.unit.as_str()
      )?;
    }
    write!(formatter, ">{}</diag>", self.text)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn renders_the_omp_diag_shape() {
    let notice = Notice {
      continuation: Some("skip=20".to_owned()),
      omitted: Some(Omitted {
        count: 3,
        unit: Unit::Files,
      }),
      ..Notice::info(NoticeKind::Pagination, "files 1-20 of 23".to_owned())
    };
    assert_eq!(
      notice.to_string(),
      r#"<diag severity="info" kind="pagination" continuation="skip=20" omitted="3 files">files 1-20 of 23</diag>"#
    );
    assert_eq!(
      Notice::warn(NoticeKind::MissingPaths, "gone".to_owned()).to_string(),
      r#"<diag severity="warn" kind="missing_paths">gone</diag>"#
    );
  }
}
