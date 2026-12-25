use super::BusFailure;
use crate::error::{Detail, Error, Refusal, Unverified};

pub(super) fn failure(error: zbus::Error) -> BusFailure {
  BusFailure::from(error)
}

pub(super) fn state<T>(result: zbus::Result<T>) -> Option<T> {
  result.map_err(failure).ok()
}

pub(super) fn accepted(
  result: zbus::Result<bool>,
  declined: impl Into<Detail>,
) -> Result<(), Error> {
  result.map_or_else(
    |error| Err(after_request(failure(error))),
    |ok| {
      if ok {
        Ok(())
      } else {
        Err(Error::Refused(Refusal::Ax {
          detail: declined.into(),
        }))
      }
    },
  )
}

pub(super) fn after_request(failure: BusFailure) -> Error {
  match failure {
    BusFailure::Silent => Error::Unverified(Unverified::AxUnconfirmed {
      detail: "the application did not answer within 5 s; the request may still run".into(),
    }),
    BusFailure::Gone | BusFailure::Other(_) => failure.into(),
  }
}

#[cfg(test)]
#[path = "ffi_tests.rs"]
mod tests;
