use super::*;

/// Every frame `bytes` makes when fed in `chunk`-byte reads, owned,
/// with whether it was over the limit.
fn frames(max: usize, bytes: &[u8], chunk: usize) -> Vec<(Vec<u8>, bool)> {
  let mut splitter = FrameSplitter::new(max);
  let mut out = Vec::new();
  for part in bytes.chunks(chunk) {
    let _ = splitter.feed(part, &mut |frame| {
      out.push(match frame {
        RawFrame::Line(line) => (line.to_vec(), false),
        RawFrame::Oversize(head) => (head.to_vec(), true),
      });
      ControlFlow::Continue(())
    });
  }
  out
}

#[test]
fn the_splitter_cuts_lines_the_same_in_any_read_size() {
  let stream = b"a\nbbbbbbbbbbbb\n\n  \ncc\nddddddddddddddd";
  let expected = vec![
    (b"a".to_vec(), false),
    (b"bbbbbbbbbb".to_vec(), true),
    (b"cc".to_vec(), false),
    (b"dddddddddd".to_vec(), true),
  ];
  for chunk in [1, 3, 64] {
    let got = frames(10, stream, chunk);
    // An oversized line is seen when it passes the limit: how much
    // of it was read then depends on the read size.
    let normalized: Vec<_> = got
      .into_iter()
      .map(|(head, oversize)| {
        if oversize {
          (head[..10].to_vec(), true)
        } else {
          (head, false)
        }
      })
      .collect();
    assert_eq!(normalized, expected, "read size {chunk}");
  }
}

#[test]
fn an_oversized_host_request_is_refused_by_id_and_the_next_frame_is_served() {
  let pad = "x".repeat(200);
  let stream = format!(
    "{{\"event\":\"host_request\",\"id\":\"h1\",\"data\":{{\"type\":\"a\",\"pad\":\"{pad}\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h2\",\"data\":{{\"type\":\"a\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h3\",\"data\":{{\"type\":\"b\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h2\",\"data\":{{\"type\":\"a\"}}}}\n\
             {{\"event\":\"stdout\",\"id\":null,\"text\":\"{pad}\"}}\n\
             {{\"event\":\"stdout\",\"id\":null,\"text\":\"ok\"}}\n"
  );
  let mut gate = Gate::new(100);
  let mut splitter = FrameSplitter::new(100);
  let mut decided = Vec::new();
  for part in stream.as_bytes().chunks(7) {
    let _ = splitter.feed(part, &mut |frame| {
      decided.push(gate.admit(frame, &|kind| kind == "a"));
      ControlFlow::Continue(())
    });
  }
  assert_eq!(
    decided,
    vec![
      Admission::Refuse {
        id: "h1".into(),
        refusal: Refusal::Oversize { max: 100 },
      },
      Admission::Serve(Event::HostRequest {
        id: "h2".into(),
        data: serde_json::json!({"type": "a"}),
        origin: crate::execution::kernel::protocol::RequestOrigin::Unstated,
      }),
      Admission::Refuse {
        id: "h3".into(),
        refusal: Refusal::KindNotServed { kind: "b".into() },
      },
      Admission::Refuse {
        id: "h2".into(),
        refusal: Refusal::DuplicateId { id: "h2".into() },
      },
      Admission::Drop(ProtocolFault::Oversize {
        kind: "stdout".into(),
        max: 100,
      }),
      Admission::Serve(Event::Stdout {
        id: None,
        text: "ok".into(),
      }),
    ]
  );
}

#[test]
fn an_oversized_frame_without_a_host_request_header_is_a_fault() {
  let mut gate = Gate::new(4);
  let decided = gate.admit(RawFrame::Oversize(b"xxxxx"), &|_| true);
  assert_eq!(
    decided,
    Admission::Fail(ProtocolFault::Oversize {
      kind: "unknown".into(),
      max: 4,
    })
  );
}

/// A frame that repeats the id of a request still in flight never
/// reaches a handler, and its one reply is `duplicate`, not `error`:
/// the runtime drops it, so it cannot settle the first request in
/// place of that request's real reply.
#[test]
fn a_repeated_id_of_a_request_in_flight_gets_a_duplicate_reply_and_no_handler() {
  let pad = "x".repeat(200);
  let stream = format!(
            "{{\"event\":\"host_request\",\"id\":\"h1\",\"data\":{{\"type\":\"a\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h1\",\"data\":{{\"type\":\"a\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h1\",\"data\":{{\"type\":\"a\",\"pad\":\"{pad}\"}}}}\n\
             {{\"event\":\"host_request\",\"id\":\"h2\",\"data\":{{\"type\":\"b\"}}}}\n"
        );
  let mut gate = Gate::new(100);
  let mut splitter = FrameSplitter::new(100);
  let mut served = Vec::new();
  let mut replies = Vec::new();
  let _ = splitter.feed(stream.as_bytes(), &mut |frame| {
    match gate.admit(frame, &|kind| kind == "a") {
      Admission::Serve(Event::HostRequest { id, .. }) => served.push(id),
      Admission::Refuse { id, refusal } => replies.push((id, refusal.reply())),
      other => panic!("unexpected admission {other:?}"),
    }
    ControlFlow::Continue(())
  });
  let duplicate = serde_json::json!({
      "status": "duplicate",
      "error": "host request id \"h1\" was already used",
  });
  assert_eq!(
    (served, replies),
    (
      vec!["h1".to_owned()],
      vec![
        ("h1".to_owned(), duplicate.clone()),
        ("h1".to_owned(), duplicate),
        (
          "h2".to_owned(),
          serde_json::json!({
              "status": "error",
              "error": "host request type \"b\" is not available in this session",
          })
        ),
      ]
    )
  );
}
