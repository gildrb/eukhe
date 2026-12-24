use crate::html::escape;
use std::sync::Arc;

use crate::auth::redirect_input::{
  parse_redirect_input, RedirectInputError, VerifiedAuthorization,
};
use anyhow::{anyhow, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn callback_host() -> String {
  std::env::var("EUKHE_OAUTH_CALLBACK_HOST").unwrap_or_else(|_| "127.0.0.1".to_string())
}

pub(crate) const CALLBACK_PORT_BASE: u16 = 53_700;
pub(crate) const CALLBACK_PORT_COUNT: u16 = 10;
const CALLBACK_PATH: &str = "/callback";

pub(crate) fn redirect_uri_for(port: u16) -> String {
  format!("http://localhost:{port}{CALLBACK_PATH}")
}

pub fn all_redirect_uris() -> Vec<String> {
  (0..CALLBACK_PORT_COUNT)
    .map(|offset| redirect_uri_for(CALLBACK_PORT_BASE + offset))
    .collect()
}

#[cfg(test)]
pub(crate) static CALLBACK_PORT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
pub(crate) fn callback_range_stages() -> bool {
  (0..CALLBACK_PORT_COUNT)
    .all(|offset| std::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT_BASE + offset)).is_ok())
}

pub type CallbackResult = Result<VerifiedAuthorization, RedirectInputError>;

#[derive(Default, Debug)]
struct CallbackShared {
  result: tokio::sync::Mutex<Option<CallbackResult>>,
  notify: tokio::sync::Notify,
}

impl CallbackShared {
  async fn settle(&self, result: CallbackResult) {
    let mut slot = self.result.lock().await;
    if slot.is_none() {
      *slot = Some(result);
      drop(slot);
      self.notify.notify_one();
    }
  }
}

#[derive(Debug)]
pub struct CallbackServer {
  shared: Arc<CallbackShared>,
  port: u16,
  _listener: Arc<TcpListener>,
  task: tokio::task::JoinHandle<()>,
}

impl Drop for CallbackServer {
  fn drop(&mut self) {
    self.task.abort();
  }
}

impl CallbackServer {
  /// # Errors
  pub async fn start(label: &str, expected_state: &str) -> Result<Self> {
    let host = callback_host();
    let mut last_error: Option<String> = None;
    for offset in 0..CALLBACK_PORT_COUNT {
      let port = CALLBACK_PORT_BASE + offset;
      let listener = match TcpListener::bind((host.as_str(), port)).await {
        Ok(listener) => Arc::new(listener),
        Err(error) => {
          last_error = Some(format!("port {port}: {error}"));
          continue;
        }
      };
      let weak_listener = Arc::downgrade(&listener);
      let shared = Arc::new(CallbackShared::default());
      let task_shared = Arc::clone(&shared);
      let expected_state = expected_state.to_string();
      let task = tokio::spawn(async move {
        loop {
          let accepted = std::future::poll_fn(|context| match weak_listener.upgrade() {
            Some(listener) => listener.poll_accept(context).map(Some),
            None => std::task::Poll::Ready(None),
          })
          .await;
          let Some(Ok((stream, _))) = accepted else {
            break;
          };
          let shared = Arc::clone(&task_shared);
          let expected_state = expected_state.clone();
          tokio::spawn(async move {
            serve_callback(stream, &shared, &expected_state).await;
          });
        }
      });
      return Ok(CallbackServer {
        shared,
        port,
        _listener: listener,
        task,
      });
    }
    Err(anyhow!(
      "Could not start the OAuth callback server: ports {CALLBACK_PORT_BASE}-{} are all in use. \
             Close other login attempts and retry. ({label}; {})",
      CALLBACK_PORT_BASE + CALLBACK_PORT_COUNT - 1,
      last_error.unwrap_or_else(|| "no candidate port bound".to_string()),
    ))
  }

  pub fn redirect_uri(&self) -> String {
    redirect_uri_for(self.port)
  }

  pub async fn wait_for_code(&self) -> CallbackResult {
    loop {
      if let Some(result) = self.shared.result.lock().await.take() {
        return result;
      }
      self.shared.notify.notified().await;
    }
  }

  #[cfg(test)]
  async fn is_settled(&self) -> bool {
    self.shared.result.lock().await.is_some()
  }
}

async fn serve_callback(mut stream: tokio::net::TcpStream, shared: &CallbackShared, state: &str) {
  let Some(request) = read_request_head(&mut stream).await else {
    let _ = write_response(
      &mut stream,
      "400 Bad Request",
      oauth_error_page("Eukhe", "Callback route not found."),
    )
    .await;
    return;
  };
  let target = request
    .lines()
    .next()
    .unwrap_or_default()
    .split_whitespace()
    .nth(1)
    .unwrap_or_default();
  let path = target.split('?').next().unwrap_or_default();
  if path != CALLBACK_PATH {
    let _ = write_response(
      &mut stream,
      "404 Not Found",
      oauth_error_page("Eukhe", "Callback route not found."),
    )
    .await;
    return;
  }
  let query = target.split_once('?').map_or("", |(_, query)| query);
  let outcome = parse_redirect_input(&format!("?{query}")).and_then(|pasted| {
    if pasted.state.is_none() {
      Err(RedirectInputError::StateMismatch)
    } else {
      pasted.verify_state(state)
    }
  });
  let (status, page) = match &outcome {
    Ok(_) => (
      "200 OK",
      oauth_success_page("Eukhe authentication completed. You can close this window."),
    ),
    Err(RedirectInputError::Provider { error, description }) => (
      "400 Bad Request",
      oauth_error_page(
        "Eukhe",
        &match description {
          Some(description) => {
            format!("Eukhe authentication failed. Error: {error} ({description})")
          }
          None => format!("Eukhe authentication failed. Error: {error}"),
        },
      ),
    ),
    Err(RedirectInputError::MissingCode) => (
      "400 Bad Request",
      oauth_error_page("Eukhe", "Missing code or state parameter."),
    ),
    Err(RedirectInputError::StateMismatch) => (
      "400 Bad Request",
      oauth_error_page("Eukhe", "State mismatch."),
    ),
  };
  shared.settle(outcome).await;
  let _ = write_response(&mut stream, status, page).await;
}

async fn read_request_head(stream: &mut tokio::net::TcpStream) -> Option<String> {
  let mut buffer = [0u8; 8192];
  let read = stream.read(&mut buffer).await.ok()?;
  if read == 0 {
    return None;
  }
  Some(String::from_utf8_lossy(&buffer[..read]).to_string())
}

async fn write_response(
  stream: &mut tokio::net::TcpStream,
  status: &str,
  body: String,
) -> std::io::Result<()> {
  let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
  stream.write_all(head.as_bytes()).await?;
  stream.write_all(body.as_bytes()).await?;
  stream.flush().await
}

fn render_page(title: &str, message: &str) -> String {
  format!(
    r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{}</title>
  <style>
    body {{ margin: 0; min-height: 100vh; display: flex; align-items: center;
           justify-content: center; padding: 24px; background: #000; color: #fff;
           font-family: ui-sans-serif, system-ui, sans-serif; text-align: center; }}
    main {{ width: 100%; max-width: 560px; }}
    h1 {{ margin: 0 0 10px; font-size: 28px; line-height: 1.15; font-weight: 650; }}
    p {{ margin: 0; line-height: 1.7; color: #a1a1aa; font-size: 15px; }}
  </style>
</head>
<body>
  <main>
    <h1>Authentication</h1>
    <p>{}</p>
  </main>
</body>
</html>"#,
    escape(title),
    escape(message),
  )
}

fn oauth_success_page(message: &str) -> String {
  render_page("Eukhe authentication completed", message)
}

fn oauth_error_page(label: &str, message: &str) -> String {
  render_page(&format!("{label} authentication failed"), message)
}

#[cfg(test)]
mod tests {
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
      return;
    }
    let blocker = std::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT_BASE)).unwrap();
    let server = CallbackServer::start("Linear", "st").await.unwrap();
    assert_ne!(server.redirect_uri(), redirect_uri_for(CALLBACK_PORT_BASE));
    assert!(server.redirect_uri().starts_with("http://localhost:5370"));
    drop(blocker);
  }

  #[tokio::test]
  async fn all_candidates_bound_fails_clearly() {
    let _ports = CALLBACK_PORT_LOCK.lock().await;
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

  #[tokio::test]
  async fn callback_hits_settle_their_outcomes_in_turn() {
    let _ports = CALLBACK_PORT_LOCK.lock().await;
    if !callback_range_stages() {
      return;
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
      return;
    }
    let server = CallbackServer::start("Linear", "st").await.unwrap();
    assert_eq!(hit(&server, "/other").await, 404);
    assert!(!server.is_settled().await);
  }

  #[tokio::test]
  async fn a_dropped_server_releases_its_port() {
    let _ports = CALLBACK_PORT_LOCK.lock().await;
    if !callback_range_stages() {
      return;
    }
    let server = CallbackServer::start("Linear", "st").await.unwrap();
    let port = server.port;
    drop(server);
    assert!(
      std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
      "port {port} is still held after the drop"
    );
  }
}
