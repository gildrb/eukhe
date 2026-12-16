//! Retry policy shared by Bedrock runtime and credential requests.

const THROTTLING_ERROR_CODES: [&str; 14] = [
    "BandwidthLimitExceeded",
    "EC2ThrottledException",
    "LimitExceededException",
    "PriorRequestNotComplete",
    "ProvisionedThroughputExceededException",
    "RequestLimitExceeded",
    "RequestThrottled",
    "RequestThrottledException",
    "SlowDown",
    "ThrottledException",
    "Throttling",
    "ThrottlingException",
    "TooManyRequestsException",
    "TransactionInProgressException",
];
const TRANSIENT_ERROR_CODES: [&str; 3] =
    ["TimeoutError", "RequestTimeout", "RequestTimeoutException"];

pub(super) const MAXIMUM_RETRY_DELAY_MS: f64 = 20_000.0;

/// The capacity and delay for a retry. Terminal errors carry no retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Retry {
    pub(super) cost: u32,
    base_ms: u32,
}

impl Retry {
    pub(super) const THROTTLING: Self = Self {
        cost: 5,
        base_ms: 500,
    };
    pub(super) const TRANSIENT: Self = Self {
        cost: 10,
        base_ms: 100,
    };

    pub(super) fn classify(
        name: &str,
        status: Option<u16>,
        transient: impl FnOnce() -> bool,
    ) -> Option<Self> {
        if status == Some(429) || THROTTLING_ERROR_CODES.contains(&name) {
            return Some(Self::THROTTLING);
        }
        (matches!(status, Some(500 | 502 | 503 | 504))
            || TRANSIENT_ERROR_CODES.contains(&name)
            || transient())
        .then_some(Self::TRANSIENT)
    }

    pub(super) fn backoff_ms(self, retry_count: u32, sample: f64) -> f64 {
        let exponent = i32::try_from(retry_count).unwrap_or(i32::MAX);
        let ceiling = (f64::from(self.base_ms) * 2f64.powi(exponent)).min(MAXIMUM_RETRY_DELAY_MS);
        (sample * ceiling).floor()
    }
}

/// `loadRestJsonErrorCode`'s `sanitizeErrorCode`.
pub(super) fn sanitize_error_code(raw: &str) -> String {
    let clean = raw.split([',', ':']).next().unwrap_or(raw);
    clean.split('#').nth(1).unwrap_or(clean).to_owned()
}
