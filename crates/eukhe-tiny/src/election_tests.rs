use super::*;
use crate::testing::ECHO;

fn connection() -> Connection {
  let (stream, _peer) = UnixStream::pair().unwrap();
  let (read, writer) = stream.into_split();
  Connection {
    reader: BufReader::new(read),
    writer,
  }
}

#[tokio::test]
async fn pong_tag_length_uses_unicode_characters() {
  let exact = "é".repeat(STR_MAX);
  let long = format!("{exact}é");
  let pong = |tag| {
    after_ping(
      connection(),
      Ok(Response::Ok {
        reply: Reply::Pong { tag },
      }),
    )
  };
  let exact_met = pong(exact.clone());
  let exact_probe = exact_met.probe_wire();
  assert_eq!(exact_probe.tag, 2);
  assert_eq!(exact_probe.text, Some(exact.as_str()));
  let long_met = pong(long);
  let long_probe = long_met.probe_wire();
  assert_eq!(long_probe.tag, 4);
  assert_eq!(long_probe.text, None);
  let error = long_met.into_error();
  assert_eq!(error.kind(), io::ErrorKind::InvalidData);
  assert_eq!(
    error.to_string(),
    "the worker's launch tag is longer than the core reads"
  );
}

#[tokio::test]
async fn probe_classifies_connect_and_call_failures() {
  assert!(matches!(
    connect_failure(io::Error::from(io::ErrorKind::NotFound)),
    Met::Missing
  ));
  assert!(matches!(
    connect_failure(io::Error::from(io::ErrorKind::ConnectionRefused)),
    Met::Missing
  ));
  assert!(matches!(
    connect_failure(io::Error::from(io::ErrorKind::PermissionDenied)),
    Met::Unreachable(_)
  ));
  assert!(matches!(
    after_ping(connection(), response(Line::Text("{".to_owned()))),
    Met::Garbled(_)
  ));
  assert!(matches!(
    after_ping(connection(), response(Line::TooLong)),
    Met::Garbled(_)
  ));
  let invalid = read_line(&mut &b"\xff\n"[..], MAX_LINE_BYTES).await;
  assert!(matches!(
    after_ping(connection(), invalid.and_then(response)),
    Met::Garbled(_)
  ));
  assert!(matches!(
    after_ping(
      connection(),
      Err(io::Error::from(io::ErrorKind::InvalidData))
    ),
    Met::Garbled(_)
  ));
  assert!(matches!(
    after_ping(connection(), response(Line::End)),
    Met::Hung
  ));
  assert!(matches!(
    after_ping(
      connection(),
      Err(io::Error::from(io::ErrorKind::UnexpectedEof))
    ),
    Met::Hung
  ));
  assert!(matches!(
    after_ping(
      connection(),
      Err(io::Error::from(io::ErrorKind::BrokenPipe))
    ),
    Met::Hung
  ));
  assert!(matches!(
    after_ping(connection(), Err(io::Error::other("serialize"))),
    Met::Hung
  ));
}

#[test]
fn heard_outcomes_keep_the_worker_wire_tags() {
  assert_eq!(heard_tag(&Ok(Response::Ok { reply: Reply::Bye })), 0);
  assert_eq!(
    heard_tag(&Ok(Response::Err {
      error: crate::protocol::WorkerFailure::BadRequest {
        message: "bad".to_owned()
      }
    })),
    1
  );
  assert_eq!(heard_tag(&response(Line::End)), 2);
  assert_eq!(heard_tag(&response(Line::Text("{".to_owned()))), 3);
  assert_eq!(
    heard_tag(&Err(io::Error::from(io::ErrorKind::BrokenPipe))),
    3
  );
}
#[tokio::test]
async fn failure_uses_the_last_outcome_for_each_why() {
  let dir = tempfile::tempdir().unwrap();
  let home = TinyHome::under(dir.path());
  let ping_error = io::Error::new(io::ErrorKind::PermissionDenied, "ping");
  assert_eq!(
    failure(
      &home,
      &ECHO,
      "ours",
      Why::Io,
      Left::Pinged(Met::Unreachable(ping_error))
    ),
    TinyError::Io {
      model: ECHO.id,
      message: "ping".to_owned()
    },
  );
  let shutdown_error = io::Error::new(io::ErrorKind::BrokenPipe, "shutdown");
  assert_eq!(
    failure(
      &home,
      &ECHO,
      "ours",
      Why::Io,
      Left::Heard(Err(shutdown_error))
    ),
    TinyError::Io {
      model: ECHO.id,
      message: "shutdown".to_owned()
    },
  );
  assert_eq!(
    failure(
      &home,
      &ECHO,
      "ours",
      Why::Protocol,
      Left::Heard(Ok(Response::Ok {
        reply: Reply::Loaded
      }))
    ),
    TinyError::Protocol {
      model: ECHO.id,
      message: "the worker answered a shutdown with Ok { reply: Loaded }".to_owned()
    },
  );
  let pong = Met::Pong {
    connection: connection(),
    tag: "theirs".to_owned(),
  };
  let mistagged = failure(&home, &ECHO, "ours", Why::Mistagged, Left::Pinged(pong));
  assert!(mistagged.to_string().contains("tag theirs, not ours"));
  let vacant = failure(
    &home,
    &ECHO,
    "ours",
    Why::Vacant,
    Left::Pinged(Met::Missing),
  );
  assert!(vacant.to_string().contains("no worker listens"));
  let launched = TinyError::Spawn {
    model: ECHO.id,
    message: "launch failed".to_owned(),
    log: home.log(ECHO.id, BACKEND),
  };
  assert_eq!(
    failure(
      &home,
      &ECHO,
      "ours",
      Why::Spawn,
      Left::NoSpawn(launched.clone())
    ),
    launched
  );
}
