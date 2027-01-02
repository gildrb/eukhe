use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StatusTone {
  Muted,
  Warning,
  Error,
}

impl StatusTone {
  pub(super) fn color(self) -> crate::preferences::theme::ThemeColor {
    match self {
      StatusTone::Muted => crate::preferences::theme::ThemeColor::Muted,
      StatusTone::Warning => crate::preferences::theme::ThemeColor::Warning,
      StatusTone::Error => crate::preferences::theme::ThemeColor::Error,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StatusKind {
  Message(StatusTone),
  AnchorLoading,
  SavedFailure,
}

#[derive(Debug, Clone)]
pub(super) struct Status {
  text: String,
  kind: StatusKind,
  expires: Option<std::time::Instant>,
}

impl Status {
  const DURATION: Duration = Duration::from_millis(4500);

  fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
  }

  pub(super) fn transient(text: &str, kind: StatusKind) -> Self {
    Self {
      text: Self::collapse(text),
      kind,
      expires: Some(std::time::Instant::now() + Self::DURATION),
    }
  }

  pub(super) fn sticky(text: &str, tone: StatusTone) -> Self {
    Self {
      text: Self::collapse(text),
      kind: StatusKind::Message(tone),
      expires: None,
    }
  }

  pub(super) fn text(&self) -> &str {
    &self.text
  }

  pub(super) fn tone(&self) -> StatusTone {
    match self.kind {
      StatusKind::Message(tone) => tone,
      StatusKind::AnchorLoading => StatusTone::Muted,
      StatusKind::SavedFailure => StatusTone::Error,
    }
  }

  pub(super) fn is_sticky(&self) -> bool {
    self.expires.is_none()
  }

  pub(super) fn expiry(&self, now: std::time::Instant) -> Option<std::time::Instant> {
    self.expires.filter(|at| now < *at)
  }
}

impl super::AgentsViewMode {
  pub(super) fn set_status_tone(&mut self, text: &str, tone: StatusTone) {
    self.status = Some(Status::transient(text, StatusKind::Message(tone)));
  }

  pub(super) fn retire_status(&mut self, kind: StatusKind) {
    if self
      .status
      .as_ref()
      .is_some_and(|status| status.kind == kind)
    {
      self.status = None;
    }
  }

  #[cfg(test)]
  pub(super) fn status_text(&self) -> Option<&str> {
    self.status.as_ref().map(Status::text)
  }

  pub(super) fn status_expiry(&self, now: std::time::Instant) -> Option<std::time::Instant> {
    self.status.as_ref().and_then(|status| status.expiry(now))
  }

  pub(super) fn expire_status(&mut self, now: std::time::Instant) -> bool {
    let expired = self
      .status
      .as_ref()
      .and_then(|status| status.expires)
      .is_some_and(|deadline| deadline <= now);
    if expired {
      self.status = None;
    }
    expired
  }

  pub(super) fn clear_sticky_status(&mut self) {
    if self.status.as_ref().is_some_and(Status::is_sticky) {
      self.status = None;
    }
  }
}
