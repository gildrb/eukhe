use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use sha2::{Digest as _, Sha256};

use crate::auth::errors::js_error;
use crate::utils::diagnostics::Thrown;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pkce {
  pub verifier: String,
  pub challenge: String,
}

pub(crate) fn base64url_encode(bytes: &[u8]) -> String {
  URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], Thrown> {
  let mut bytes = [0_u8; N];
  getrandom::fill(&mut bytes).map_err(|error| js_error(error.to_string()))?;
  Ok(bytes)
}

/// # Errors
pub fn generate_pkce() -> Result<Pkce, Thrown> {
  let verifier = base64url_encode(&random_bytes::<32>()?);
  let challenge = base64url_encode(&Sha256::digest(verifier.as_bytes()));
  Ok(Pkce {
    verifier,
    challenge,
  })
}
