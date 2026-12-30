use super::*;

async fn hit(server: &CallbackServer, target: &str) -> u16 {
  reqwest::Client::new()
    .get(format!("http://127.0.0.1:{}{target}", server.port))
    .send()
    .await
    .unwrap()
    .status()
    .as_u16()
}

#[tokio::test]
async fn falls_back_to_the_next_free_port() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  if !callback_range_stages() {
    return; // the range is busy: this run cannot stage it.
  }
  // The base port is occupied, so the login lands on a later
  // candidate (a leaked login cannot wedge all of them).
  let blocker = std::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT_BASE)).unwrap();
  let server = CallbackServer::start("Linear", "st").await.unwrap();
  assert_ne!(server.redirect_uri(), redirect_uri_for(CALLBACK_PORT_BASE));
  assert!(server.redirect_uri().starts_with("http://localhost:5370"));
  drop(blocker);
}

#[tokio::test]
async fn all_candidates_bound_fails_clearly() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  // Whatever this run cannot bind is held elsewhere: busy either way.
  let _blockers: Vec<std::net::TcpListener> = (0..CALLBACK_PORT_COUNT)
    .filter_map(|offset| {
      std::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT_BASE + offset)).ok()
    })
    .collect();
  let error = CallbackServer::start("Linear", "st")
    .await
    .unwrap_err()
    .to_string();
  assert!(error.contains("Could not start the OAuth callback server"));
}

/// Every callback-route hit settles its outcome, and taking one
/// re-arms the slot for the next hit (a retried browser login).
#[tokio::test]
async fn callback_hits_settle_their_outcomes_in_turn() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  if !callback_range_stages() {
    return; // the range is busy: this run cannot stage it.
  }
  let server = CallbackServer::start("Linear", "the-state").await.unwrap();
  assert_eq!(hit(&server, "/callback?code=x&state=other").await, 400);
  assert_eq!(
    server.wait_for_code().await,
    Err(RedirectInputError::StateMismatch)
  );
  assert_eq!(
    hit(
      &server,
      "/callback?error=access_denied&error_description=no+way"
    )
    .await,
    400
  );
  assert_eq!(
    server.wait_for_code().await,
    Err(RedirectInputError::Provider {
      error: "access_denied".to_string(),
      description: Some("no way".to_string()),
    })
  );
  assert_eq!(hit(&server, "/callback?code=x").await, 400);
  assert_eq!(
    server.wait_for_code().await,
    Err(RedirectInputError::StateMismatch)
  );
  assert_eq!(
    hit(&server, "/callback?code=the-code&state=the-state").await,
    200
  );
  assert_eq!(
    server.wait_for_code().await,
    Ok(VerifiedAuthorization {
      code: "the-code".to_string(),
      state: "the-state".to_string()
    })
  );
}

#[tokio::test]
async fn unknown_route_is_404_without_settling() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  if !callback_range_stages() {
    return; // the range is busy: this run cannot stage it.
  }
  let server = CallbackServer::start("Linear", "st").await.unwrap();
  assert_eq!(hit(&server, "/other").await, 404);
  assert!(!server.is_settled().await);
}

/// Dropping the server frees its port at once, even while the accept
/// loop waits: the next login rebinds the same candidate.
#[tokio::test]
async fn a_dropped_server_releases_its_port() {
  let _ports = CALLBACK_PORT_LOCK.lock().await;
  if !callback_range_stages() {
    return; // the range is busy: this run cannot stage it.
  }
  let server = CallbackServer::start("Linear", "st").await.unwrap();
  let port = server.port;
  drop(server);
  assert!(
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
    "port {port} is still held after the drop"
  );
}
