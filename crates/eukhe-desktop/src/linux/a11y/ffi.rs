//! How a reply from the accessibility bus becomes a value. The bus hands back
//! a `zbus` error and a yes-or-no answer; here they are sorted once, so no
//! call site re-decides what a failed read or an unanswered write means.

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
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::Refused(Refusal::Ax {
            detail: declined.into(),
        })),
        Err(error) => Err(after_request(failure(error))),
    }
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
mod tests {
    use super::*;
    use zbus::fdo;
    use zbus::Error as Zbus;

    #[test]
    fn an_answer_decides_only_between_confirmed_and_declined() {
        assert_eq!(accepted(Ok(true), "refused"), Ok(()));
        assert_eq!(
            accepted(Ok(false), "refused"),
            Err(Error::Refused(Refusal::Ax {
                detail: "refused".into()
            }))
        );
    }

    #[test]
    fn an_unanswered_write_says_it_may_still_run() {
        let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
        assert_eq!(
            accepted(Err(Zbus::InputOutput(timed_out.into())), "refused"),
            Err(Error::Unverified(Unverified::AxUnconfirmed {
                detail: "the application did not answer within 5 s; the request may still run"
                    .into()
            }))
        );
    }

    #[test]
    fn a_vanished_element_reads_as_vanished_never_as_unconfirmed() {
        // Classification reads the error variant only, never the reply it
        // carries, so a failure without a message is enough.
        let kind = Zbus::FDO(Box::new(fdo::Error::UnknownObject(
            "org.freedesktop.DBus.Error.UnknownObject".into(),
        )));
        assert_eq!(
            accepted(Err(kind), "refused"),
            Err(Error::Refused(Refusal::Vanished))
        );
    }
}
