use std::future::Future;

use eukhe_chord::context::AbortSignal;
use reqwest::header::HeaderMap;

use super::diagnostics::{ErrorObject, Thrown};
use super::headers::joined_header;
use super::js::js_parse_float;
use super::now_ms;
use super::retry::RetryWait;
use super::sleep::{sleep, timer_duration};
use eukhe_types::calendar::checked_epoch_ms;

const DEFAULT_MAX_RETRY_DELAY_MS: f64 = 60_000.0;

/// Options of [`retry_provider_request`].
#[derive(Debug, Clone, Default)]
pub struct ProviderRetryOptions {
  /// Retries after the first attempt. Default 0.
  pub max_retries: Option<u32>,
  /// Cap on a server-requested delay; above it the request fails at once.
  /// Default 60 000; 0 disables the cap.
  pub max_retry_delay_ms: Option<f64>,
  pub signal: Option<AbortSignal>,
  /// HTTP statuses that fail at once although the default policy would retry them.
  pub no_retry_statuses: Vec<u16>,
}

impl ProviderRetryOptions {
  /// The retry policy of one provider request: its abort signal, its retry
  /// budget and delay cap. `default_max_retries` fills a request that sets
  /// none (the classifier and capability dialects retry twice); no status
  /// is exempt unless the caller adds it.
  #[must_use]
  pub fn of<M>(
    request: &crate::types::ProviderRequestOptions<M>,
    default_max_retries: Option<u32>,
  ) -> Self {
    Self {
      max_retries: request.max_retries.or(default_max_retries),
      max_retry_delay_ms: request.max_retry_delay_ms,
      signal: request.signal.clone(),
      no_retry_statuses: Vec::new(),
    }
  }
}

/// A provider SDK error (`status` and `headers` properties present, `status`
/// undefined or a number, `headers` undefined or `Headers`).
struct ProviderError<'a> {
  status: Option<f64>,
  headers: Option<&'a HeaderMap>,
  message: &'a str,
}

fn as_provider_error(error: &Thrown) -> Option<ProviderError<'_>> {
  let object = error.downcast_ref::<ErrorObject>()?;
  let status = if let Some(value) = object.status.as_ref()? {
    Some(value.as_f64()?)
  } else {
    None
  };
  let headers = object.headers.as_ref()?.as_ref();
  Some(ProviderError {
    status,
    headers,
    message: &object.message,
  })
}

fn is_retryable_provider_error(error: &ProviderError<'_>) -> bool {
  if let Some(should_retry) = error
    .headers
    .and_then(|headers| joined_header(headers, "x-should-retry"))
  {
    if should_retry == "true" {
      return true;
    }
    if should_retry == "false" {
      return false;
    }
  }
  // HTTP statuses are whole numbers; compare them as integers.
  error.status.is_none_or(|status| {
    let whole = status.fract() == 0.0;
    #[allow(clippy::cast_possible_truncation)]
    let status = status as i64;
    (whole && matches!(status, 408 | 409 | 429)) || status >= 500
  })
}

fn validate_server_retry_delay_ms(
  delay_ms: f64,
  max_retry_delay_ms: Option<f64>,
  provider_error_message: &str,
) -> Result<f64, Thrown> {
  let max_delay_ms = max_retry_delay_ms.unwrap_or(DEFAULT_MAX_RETRY_DELAY_MS);
  if max_delay_ms > 0.0 && delay_ms > max_delay_ms {
    return Err(
      ErrorObject::new(RetryWait::refusal(
        delay_ms,
        max_delay_ms,
        provider_error_message,
      ))
      .thrown(),
    );
  }
  Ok(delay_ms)
}

fn get_retry_delay_ms(
  error: &ProviderError<'_>,
  retry_index: u32,
  max_retry_delay_ms: Option<f64>,
) -> Result<f64, Thrown> {
  if let Some(delay) = error.headers.and_then(server_delay_ms) {
    return validate_server_retry_delay_ms(delay, max_retry_delay_ms, error.message);
  }

  let exponent = i32::try_from(retry_index).unwrap_or(i32::MAX);
  let exponential_delay = (0.5 * 2f64.powi(exponent)).min(8.0) * 1000.0;
  Ok(exponential_delay * (1.0 - rand::random::<f64>() * 0.25))
}

fn server_delay_ms(headers: &HeaderMap) -> Option<f64> {
  if let Some(delay) = joined_header(headers, "retry-after-ms")
    .map(|value| js_parse_float(&value))
    .filter(|value| value.is_finite())
  {
    return Some(delay);
  }
  let raw = joined_header(headers, "retry-after").filter(|value| !value.is_empty())?;
  let seconds = js_parse_float(&raw);
  if seconds.is_nan() {
    #[allow(clippy::cast_precision_loss)] // Real epoch milliseconds fit the mantissa.
    let now = now_ms() as f64;
    return parse_http_date(&raw).map(|date| date - now);
  }
  let delay = seconds * 1000.0;
  delay.is_finite().then_some(delay)
}

/// The twelve English month spellings, in calendar order; a month's ordinal
/// is its index plus one. Exact case: both header parsers accept only these
/// spellings.
const MONTHS: [&str; 12] = [
  "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Month spelling and clock acceptance differ across provider headers.
fn month_number(name: &[u8]) -> Option<u8> {
  let name = std::str::from_utf8(name).ok()?;
  month_ordinal(name)
}

/// The calendar ordinal of an exact spelling from [`MONTHS`].
pub(crate) fn month_ordinal(name: &str) -> Option<u8> {
  let position = MONTHS.iter().position(|month| *month == name)?;
  u8::try_from(position + 1).ok()
}

fn folded_month(name: &str) -> Option<u8> {
  let [first, second, third] = name.as_bytes() else {
    return None;
  };
  month_number(&[
    first.to_ascii_uppercase(),
    second.to_ascii_lowercase(),
    third.to_ascii_lowercase(),
  ])
}

pub(crate) struct HttpDate<'a> {
  year: i64,
  month: u8,
  day: i64,
  pub(crate) time: &'a str,
}

impl<'a> HttpDate<'a> {
  fn read_fields(
    fields: &mut std::str::SplitWhitespace<'a>,
    parse_month: impl FnOnce(&str) -> Option<u8>,
  ) -> Option<Self> {
    Some(Self {
      day: fields.nth(1)?.parse().ok()?,
      month: parse_month(fields.next()?)?,
      year: fields.next()?.parse().ok()?,
      time: fields.next()?,
    })
  }

  /// Both cloud signing and OAuth require exactly six fields and literal GMT.
  pub(crate) fn gmt(value: &'a str) -> Option<Self> {
    let mut fields = value.split_whitespace();
    let date = Self::read_fields(&mut fields, |name| month_number(name.as_bytes()))?;
    (fields.next()? == "GMT" && fields.next().is_none()).then_some(date)
  }

  /// Stream failures only require a zone field; trailing fields are ignored.
  pub(super) fn stream_header(value: &'a str) -> Option<Self> {
    let mut fields = value.split_whitespace();
    let date = Self::read_fields(&mut fields, folded_month)?;
    fields.next()?;
    Some(date)
  }

  pub(crate) fn millis(&self, clock: [i64; 3]) -> Option<i64> {
    checked_epoch_ms(self.year, self.month, self.day, clock)
  }

  pub(crate) fn prefix_millis(&self) -> Option<i64> {
    let mut fields = self.time.split(':');
    self.millis(clock_prefix(&mut fields)?)
  }
}

fn clock_prefix(fields: &mut std::str::Split<'_, char>) -> Option<[i64; 3]> {
  Some([
    fields.next()?.parse().ok()?,
    fields.next()?.parse().ok()?,
    fields.next()?.parse().ok()?,
  ])
}

/// `Date.parse` of an HTTP-date (RFC 9110: IMF-fixdate, obsolete RFC 850,
/// or asctime), the formats a `Retry-After` date takes, in Unix milliseconds.
pub(crate) fn parse_http_date(text: &str) -> Option<f64> {
  let mut parts = [""; 6];
  let mut count = 0;
  for field in text.split([' ', ',']).filter(|part| !part.is_empty()) {
    *parts.get_mut(count)? = field;
    count += 1;
  }
  let (day, month, year, time) = match &parts[..count] {
    // IMF-fixdate: `Sun, 06 Nov 1994 08:49:37 GMT`; asctime: `Sun Nov  6 08:49:37 1994`.
    [_, day, month, year, time, "GMT"] | [_, month, day, time, year] => (
      day.parse().ok()?,
      folded_month(month)?,
      year.parse::<i64>().ok()?,
      *time,
    ),
    // RFC 850: `Sunday, 06-Nov-94 08:49:37 GMT`.
    [_, date, time, "GMT"] => {
      let mut fields = date.split('-');
      let day = fields.next()?.parse().ok()?;
      let month = folded_month(fields.next()?)?;
      let year: i64 = fields.next()?.parse().ok()?;
      (
        day,
        month,
        year.checked_add(if year < 50 { 2000 } else { 1900 })?,
        *time,
      )
    }
    _ => return None,
  };
  let mut clock = time.split(':');
  let [hours, minutes, seconds] = clock_prefix(&mut clock)?;
  if clock.next().is_some()
    || !(1..=31).contains(&day)
    || hours > 23
    || minutes > 59
    || seconds > 59
  {
    return None;
  }
  let date = HttpDate {
    year,
    month,
    day,
    time,
  };
  let millis = date.millis([hours, minutes, seconds])?;
  // Millisecond timestamps of real dates are far below 2^53.
  #[allow(clippy::cast_precision_loss)]
  Some(millis as f64)
}

fn create_abort_error() -> Thrown {
  ErrorObject::named("AbortError", "Request aborted").thrown()
}

/// Sleep `ms` (at least 0) unless `signal` aborts.
async fn abortable_sleep(ms: f64, signal: Option<&AbortSignal>) -> Result<(), Thrown> {
  let Some(signal) = signal else {
    tokio::time::sleep(timer_duration(ms)).await;
    return Ok(());
  };
  sleep(ms, signal).await.map_err(|_| create_abort_error())
}

/// Reproduce the retry behavior of the `OpenAI` and Anthropic SDKs with an
/// interruptible backoff sleep (their built-in timers ignore the request
/// signal, so callers run the SDK request with no retries and wrap it here).
/// Server-requested delays above `max_retry_delay_ms` fail at once.
///
/// # Errors
///
/// The last request error; an `AbortError` ("Request aborted") when the
/// signal aborts; the retry-delay cap error.
pub async fn retry_provider_request<T, F, Fut>(
  mut request: F,
  options: &ProviderRetryOptions,
) -> Result<T, Thrown>
where
  F: FnMut() -> Fut,
  Fut: Future<Output = Result<T, Thrown>>,
{
  let max_retries = options.max_retries.unwrap_or(0);
  let mut retries_remaining = max_retries;
  loop {
    let error = match request().await {
      Ok(value) => return Ok(value),
      Err(error) => error,
    };
    if options.signal.as_ref().is_some_and(AbortSignal::aborted) {
      return Err(create_abort_error());
    }
    let Some(provider_error) = as_provider_error(&error) else {
      return Err(error);
    };
    if retries_remaining == 0 || !is_retryable_provider_error(&provider_error) {
      return Err(error);
    }
    if provider_error.status.is_some_and(|status| {
      options
        .no_retry_statuses
        .iter()
        .any(|&listed| f64::from(listed).total_cmp(&status).is_eq())
    }) {
      return Err(error);
    }
    let retry_index = max_retries - retries_remaining;
    retries_remaining -= 1;
    let delay = get_retry_delay_ms(&provider_error, retry_index, options.max_retry_delay_ms)?;
    abortable_sleep(delay, options.signal.as_ref()).await?;
  }
}

#[cfg(test)]
#[path = "provider_retry_tests.rs"]
mod tests;
