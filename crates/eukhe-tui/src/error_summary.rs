use crate::theme::{Theme, ThemeColor};
use crate::width::wrap_line;
use crate::{Line, Span};

#[must_use]
pub fn normalize_error_details(text: &str) -> String {
  let stripped = strip_ansi(text);
  let unified = stripped.replace("\r\n", "\n").replace('\r', "\n");
  unified.trim_end().to_string()
}

#[must_use]
pub fn strip_ansi(text: &str) -> String {
  crate::ansi::strip_ansi(text)
}

#[must_use]
pub fn should_collapse_error_details(text: &str) -> bool {
  normalize_error_details(text).contains('\n')
}

const LOGIN_EXPIRED_REPORT: &str = "The stored login expired and its refresh failed.";

const LOGIN_FIX: &str = "Fix: run eukhe and type /login";

#[must_use]
pub fn format_inline_login_recovery_message(text: &str) -> Option<String> {
  let normalized = normalize_error_details(text);
  let base = normalized
    .strip_suffix(&format!("\n\n{LOGIN_EXPIRED_REPORT}"))?
    .trim_end();
  if base.is_empty() || should_collapse_error_details(base) {
    return None;
  }
  Some(format!("{base} - {LOGIN_EXPIRED_REPORT}"))
}

const MISSING_KEY_PREFIX: &str = "No API key for provider: ";

const PARKED_MARKER: &str = " parked until ";

const RUN_LIMIT_MARKER: &str = "(maxToolRounds)";

fn is_login_check_fault(normalized: &str) -> bool {
  normalized
    .to_ascii_lowercase()
    .contains("credential validation")
    && normalized
      .split(|c: char| !c.is_ascii_digit())
      .any(|digits| digits.len() == 3 && digits.starts_with('5'))
}

#[must_use]
pub fn failure_report(error: &str, provider: Option<&str>) -> Option<String> {
  let normalized = normalize_error_details(error);
  if normalized.contains(LOGIN_EXPIRED_REPORT)
    || normalized.contains(LOGIN_FIX)
    || normalized.contains(RUN_LIMIT_MARKER)
  {
    return None;
  }
  if normalized.contains(PARKED_MARKER) {
    return Some("The turn goes on by itself at the reset.".to_string());
  }
  if is_login_check_fault(&normalized) {
    let provider = provider
      .map(str::trim)
      .filter(|provider| !provider.is_empty())
      .unwrap_or("The provider");
    return Some(format!(
      "{provider} could not check the login: a fault on its side."
    ));
  }
  let provider = normalized
    .split_once(MISSING_KEY_PREFIX)
    .and_then(|(_, rest)| rest.split_whitespace().next())
    .map(|provider| provider.trim_end_matches(['.', ',', ';', '"', '\'']))
    .filter(|provider| !provider.is_empty());
  Some(match provider {
    Some(provider) => {
      format!("{provider} has no credentials, and no other configured model took the turn.")
    }
    None => "No other configured model took the turn.".to_string(),
  })
}

fn starts_stack_context(line: &str) -> bool {
  line.starts_with("Traceback ")
    || (line.starts_with("File ") && line.contains(", line "))
    || (line.starts_with("Cell In[") && line.contains(", line "))
    || line.starts_with("---->")
}

fn is_stack_context_line(raw: &str) -> bool {
  starts_stack_context(raw.trim_start()) || raw.starts_with(' ') || raw.starts_with('\t')
}

#[must_use]
pub fn summarize_error_details(text: &str) -> String {
  let normalized = normalize_error_details(text);
  let lines: Vec<&str> = normalized
    .split('\n')
    .filter(|line| !line.trim().is_empty())
    .collect();
  if lines.is_empty() {
    return "Error".to_string();
  }
  if lines.len() > 1 && starts_stack_context(lines[0].trim()) {
    for line in lines.iter().rev() {
      if !is_stack_context_line(line) {
        return line.trim().to_string();
      }
    }
    return "Error".to_string();
  }
  lines[0].trim().to_string()
}

fn display_content(text: &str, summary: Option<&str>, expanded: bool) -> Option<String> {
  let text = normalize_error_details(text);
  if text.is_empty() {
    return None;
  }
  let collapsed = should_collapse_error_details(&text);
  let content = if collapsed && !expanded {
    let summary = match summary {
      Some(summary) => normalize_error_details(summary),
      None => summarize_error_details(&text),
    };
    format!("{summary} ")
  } else {
    text
  };
  Some(content)
}

#[must_use]
pub fn render_collapsible_error(
  text: &str,
  summary: Option<&str>,
  expanded: bool,
  color: ThemeColor,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let Some(content) = display_content(text, summary, expanded) else {
    return Vec::new();
  };
  let style = theme.fg_style(color);
  let content_width = width.saturating_sub(1).max(1);
  let mut out: Vec<Line> = Vec::new();
  for raw in content.split('\n') {
    let styled: Line = if raw.is_empty() {
      Vec::new()
    } else {
      vec![Span::styled(raw.to_string(), style)]
    };
    for mut line in wrap_line(&styled, content_width) {
      let mut row: Line = vec![Span::raw(" ")];
      row.append(&mut line);
      out.push(crate::chat::pad_to(
        row,
        width,
        crate::style::Style::default(),
      ));
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn strip_and_summarize() {
    let text = "Traceback (most recent call last):\n  File \"x.py\", line 1\nValueError: boom";
    assert_eq!(summarize_error_details(text), "ValueError: boom");
    assert!(should_collapse_error_details(text));
    assert!(!should_collapse_error_details("single line"));
    assert_eq!(normalize_error_details("a\r\nb\u{1b}[31m"), "a\nb");
    assert_eq!(
      strip_ansi("\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
      "link"
    );
  }

  #[test]
  fn inline_login_recovery_merges_suffix_terminated_errors() {
    assert_eq!(
            format_inline_login_recovery_message(
                "OAuth token refresh failed for \"local-inference\": invalid_grant\n\nThe stored login expired and its refresh failed."
            )
            .as_deref(),
            Some(
                "OAuth token refresh failed for \"local-inference\": invalid_grant - The stored login expired and its refresh failed."
            )
        );
    assert_eq!(
      format_inline_login_recovery_message(
        "Auth failed. \r\n\r\nThe stored login expired and its refresh failed.\u{1b}[0m"
      )
      .as_deref(),
      Some("Auth failed. - The stored login expired and its refresh failed.")
    );
  }

  #[test]
  fn inline_login_recovery_keeps_the_normal_error_paths() {
    assert_eq!(
      format_inline_login_recovery_message("Authentication failed for \"local-inference\"."),
      None
    );
    assert_eq!(
      format_inline_login_recovery_message(
        "Auth failed.\n\nThe stored login expired and its refresh failed.\nProvider degraded."
      ),
      None
    );
    assert_eq!(
      format_inline_login_recovery_message("The stored login expired and its refresh failed."),
      None
    );
    assert_eq!(
      format_inline_login_recovery_message("\n\nThe stored login expired and its refresh failed."),
      None
    );
    assert_eq!(
      format_inline_login_recovery_message(
        "Auth failed\nfor provider.\n\nThe stored login expired and its refresh failed."
      ),
      None
    );
  }

  #[test]
  fn failure_report_says_how_the_turn_ended() {
    let reports = [
            failure_report("Error: No API key for provider: cloudflare-ai-gateway", None),
            failure_report(
                "! Error: Retry failed after 2 attempts: No API key for provider: anthropic.",
                None,
            ),
            failure_report("Error: 529 overloaded", None),
            failure_report(
                "! Error: Retry failed after 3 attempts: 503 credential validation failed",
                Some("Anthropic"),
            ),
            failure_report("Error: 503 credential validation failed", None),
            failure_report("Error: 401 credential validation failed", Some("Anthropic")),
            failure_report(
                "Provider requested a 172800s wait before retrying (above retry.provider.maxRetryDelayMs=15000ms). Session parked until 2026-10-23T14:05:00.000Z and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit",
                None,
            ),
            failure_report(
                "Auth failed.\n\nThe stored login expired and its refresh failed.",
                None,
            ),
            failure_report(
                "The run ended: anthropic has no usable login (OAuth refresh failed for anthropic: 400), and no other signed-in provider can take the run. Fix: run eukhe and type /login anthropic",
                None,
            ),
        ];
    assert_eq!(
      reports,
      [
        Some(
          "cloudflare-ai-gateway has no credentials, and no other configured model took the turn."
            .to_string()
        ),
        Some(
          "anthropic has no credentials, and no other configured model took the turn.".to_string()
        ),
        Some("No other configured model took the turn.".to_string()),
        Some("Anthropic could not check the login: a fault on its side.".to_string()),
        Some("The provider could not check the login: a fault on its side.".to_string()),
        Some("No other configured model took the turn.".to_string()),
        Some("The turn goes on by itself at the reset.".to_string()),
        None,
        None,
      ]
    );
  }
}
