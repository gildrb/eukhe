use std::sync::Arc;

use crate::types::FetchFunction;
use crate::utils::diagnostics::{type_error, Thrown};

pub trait AiBinding: Send + Sync {
  fn ai_gateway_log_id(&self) -> Option<String>;
  fn fetch(&self) -> Option<FetchFunction>;
}

pub const CLOUDFLARE_GATEWAY_BINDING_AUTH_SENTINEL: &str = "cloudflare-gateway-binding";

/// # Errors
pub fn create_ai_binding_fetch(binding: &dyn AiBinding) -> Result<FetchFunction, Thrown> {
  let Some(binding_fetch) = binding.fetch() else {
    return Err(type_error(
      "createAiBindingFetch: the AI binding does not expose fetch()",
    ));
  };
  Ok(Arc::new(move |request| binding_fetch(request)))
}

#[cfg(test)]
#[path = "cloudflare_ai_binding_tests.rs"]
mod tests;
