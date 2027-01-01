use anyhow::{Context, Result};

const MAX_OAUTH_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthHttpRequest {
  pub method: OAuthHttpMethod,
  pub url: String,
  pub headers: Vec<(String, String)>,
  pub body: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthHttpMethod {
  Get,
  Post,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthHttpResponse {
  pub status: u16,
  pub headers: Vec<(String, String)>,
  pub body: String,
}
impl OAuthHttpResponse {
  #[must_use]
  pub fn header(&self, name: &str) -> Option<&str> {
    let name = name.to_ascii_lowercase();
    self
      .headers
      .iter()
      .find(|(header, _)| *header == name)
      .map(|(_, value)| value.as_str())
  }

  #[must_use]
  pub fn content_type(&self) -> Option<String> {
    self.header("content-type").map(|value| {
      value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
    })
  }
}

pub trait OAuthHttp: Send + Sync {
  fn request(
    &self,
    request: OAuthHttpRequest,
  ) -> futures::future::BoxFuture<'_, Result<OAuthHttpResponse>>;
}

pub struct ReqwestOAuthHttp {
  client: reqwest::Client,
}

impl Default for ReqwestOAuthHttp {
  fn default() -> Self {
    Self::new()
  }
}

impl ReqwestOAuthHttp {
  /// # Panics
  #[must_use]
  pub fn new() -> Self {
    ReqwestOAuthHttp {
      client: reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("reqwest client construction cannot fail with no TLS config"),
    }
  }
}

impl OAuthHttp for ReqwestOAuthHttp {
  fn request(
    &self,
    request: OAuthHttpRequest,
  ) -> futures::future::BoxFuture<'_, Result<OAuthHttpResponse>> {
    Box::pin(async move {
      let method = match request.method {
        OAuthHttpMethod::Get => reqwest::Method::GET,
        OAuthHttpMethod::Post => reqwest::Method::POST,
      };
      let mut builder = self.client.request(method, &request.url);
      for (name, value) in &request.headers {
        builder = builder.header(name, value);
      }
      if let Some(body) = &request.body {
        builder = builder.body(body.clone());
      }
      let response = builder
        .send()
        .await
        .with_context(|| format!("{} {} failed", method_label(request.method), request.url))?;
      let status = response.status().as_u16();
      let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
          (
            name.as_str().to_ascii_lowercase(),
            value.to_str().unwrap_or_default().to_string(),
          )
        })
        .collect();
      let bytes = super::response_body(response, MAX_OAUTH_BYTES)
        .await
        .with_context(|| {
          format!(
            "{} {} body read failed",
            method_label(request.method),
            request.url
          )
        })?;
      let body = String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
      Ok(OAuthHttpResponse {
        status,
        headers,
        body,
      })
    })
  }
}

fn method_label(method: OAuthHttpMethod) -> &'static str {
  match method {
    OAuthHttpMethod::Get => "GET",
    OAuthHttpMethod::Post => "POST",
  }
}

#[cfg(test)]
#[path = "oauth_http_tests.rs"]
mod tests;
