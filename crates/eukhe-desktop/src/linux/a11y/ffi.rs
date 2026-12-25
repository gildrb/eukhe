use super::BusFailure;
use crate::error::{Detail, Error, Refusal, Unverified};

/// The bus failure one failed request explains: the element or its
/// application vanished, the application stayed silent, or something else.
pub(super) fn failure(error: zbus::Error) -> BusFailure {
  BusFailure::from(error)
}

/// Decodes one property read: the element's answer when it came, `None` where
/// the request failed.
pub(super) fn state<T>(result: zbus::Result<T>) -> Option<T> {
  result.map_err(failure).ok()
}

/// Decodes one method the application answers yes or no: acceptance, a
/// refusal that sent nothing, or — when the app never answered — a request
/// that may still run.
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

/// A failed action or write: a request the app never answered may have run.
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
