use std::time::{Duration, Instant};

use crate::render::style::Style;
use crate::{Line, Span};

pub const TOAST_TTL: Duration = Duration::from_secs(3);

pub const TOAST_STACK_LIMIT: usize = 3;

#[derive(Debug, Clone)]
struct Toast {
  text: String,
  repeats: usize,
  expires_at: Instant,
}

impl Toast {
  fn new(text: String) -> Self {
    let now = Instant::now();
    Toast {
      text,
      repeats: 1,
      expires_at: expiry(now),
    }
  }

  fn label(&self) -> String {
    if self.repeats > 1 {
      format!(
        "{text} (x{repeats})",
        text = self.text,
        repeats = self.repeats
      )
    } else {
      self.text.clone()
    }
  }
}

fn expiry(now: Instant) -> Instant {
  now.checked_add(TOAST_TTL).unwrap_or(now)
}

#[derive(Debug, Default)]
pub struct Toasts {
  entries: Vec<Toast>,
}

impl Toasts {
  pub fn push(&mut self, text: impl Into<String>) {
    let text = text.into();
    let now = Instant::now();
    if let Some(index) = self
      .entries
      .iter()
      .rposition(|toast| toast.text == text && toast.expires_at > now)
    {
      let mut toast = self.entries.remove(index);
      toast.expires_at = expiry(Instant::now());
      toast.repeats += 1;
      self.entries.push(toast);
    } else {
      self.entries.push(Toast::new(text));
    }
    while self.entries.len() > TOAST_STACK_LIMIT {
      self.entries.remove(0);
    }
  }

  pub fn prune_expired(&mut self, now: Instant) -> bool {
    let before = self.entries.len();
    self.entries.retain(|toast| toast.expires_at > now);
    before != self.entries.len()
  }

  #[must_use]
  pub fn next_expiry(&self) -> Option<Instant> {
    self.entries.iter().map(|toast| toast.expires_at).min()
  }

  pub fn active(&self, now: Instant) -> Vec<String> {
    self
      .entries
      .iter()
      .filter(|toast| toast.expires_at > now)
      .map(Toast::label)
      .collect()
  }

  #[cfg(test)]
  pub(crate) fn age_by(&mut self, age: Duration) {
    let now = Instant::now();
    for toast in &mut self.entries {
      toast.expires_at = toast.expires_at.checked_sub(age).unwrap_or(now);
    }
  }
}

#[must_use]
pub fn render_toasts(toasts: &[String], width: usize, style: Style) -> Vec<Line> {
  toasts
    .iter()
    .map(|text| {
      let pill = crate::render::width::truncate_to_width(&format!(" {text} "), width, "");
      let col = width.saturating_sub(crate::render::width::str_width(&pill));
      vec![Span::raw(" ".repeat(col)), Span::styled(pill, style)]
    })
    .collect()
}

#[cfg(test)]
mod tests;
