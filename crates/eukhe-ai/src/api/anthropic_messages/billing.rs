use eukhe_types::pi_ai::JsonValue;
use sha2::{Digest, Sha256};

use super::tags::{BlockType, Role};
use crate::utils::wire_type::{wire_tag, wire_type};

/// The billing block's text prefix.
pub(crate) const BILLING_HEADER_PREFIX: &str = "x-anthropic-billing-header:";

/// Salt of the `cc_version` fingerprint (Claude Code `computeFingerprint`).
const FINGERPRINT_SALT: &str = "59cf53e54c78";

/// UTF-16 indexes of the first user turn the fingerprint samples.
const FINGERPRINT_INDEXES: [usize; 3] = [4, 7, 20];

/// The attestation placeholder [`patch_cch`] overwrites.
const CCH_PLACEHOLDER: &[u8] = b"cch=00000";

/// Seed of the `cch` XXH64 attestation.
const CCH_SEED: u64 = 0x4d65_9218_e32a_3268;

/// The serialized prefix of a billing block that opens `system`. `messages`
/// serializes before `system`, so user content can never forge it.
const BILLING_SYSTEM_MARKER: &[u8] =
  b"\"system\":[{\"type\":\"text\",\"text\":\"x-anthropic-billing-header:";

/// How far after [`BILLING_SYSTEM_MARKER`] the placeholder may sit.
const CCH_SEARCH_WINDOW: usize = 150;

/// The billing block text for `first_user_text` (the first user turn's
/// text, [`first_user_text`]) under Claude Code `version`.
pub(crate) fn billing_header(first_user_text: &str, version: &str) -> String {
  let units: Vec<u16> = first_user_text.encode_utf16().collect();
  let sampled: String = FINGERPRINT_INDEXES
    .iter()
    .map(|&index| {
      units.get(index).map_or('0', |&unit| {
        // A lone surrogate hashes as U+FFFD, like JS UTF-8 encoding.
        char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER)
      })
    })
    .collect();
  let digest = Sha256::digest(format!("{FINGERPRINT_SALT}{sampled}{version}").as_bytes());
  let suffix: String = digest
    .iter()
    .flat_map(|byte| [byte >> 4, byte & 0x0f])
    .take(3)
    .map(|nibble| char::from_digit(u32::from(nibble), 16).unwrap_or('0'))
    .collect();
  format!("{BILLING_HEADER_PREFIX} cc_version={version}.{suffix}; cc_entrypoint=cli; cch=00000;")
}

/// The text of the first wire user turn: its string content, or its first
/// non-blank text block; a turn that opens with an image and no text
/// yields "".
pub(crate) fn first_user_text(wire_messages: &[JsonValue]) -> &str {
  wire_messages
    .iter()
    .filter(|message| wire_tag(message, "role") == Some(Role::User))
    .find_map(|message| match message.get("content") {
      Some(JsonValue::String(text)) if !text.trim().is_empty() => Some(text.as_str()),
      Some(JsonValue::Array(blocks)) => blocks
        .iter()
        .find_map(|block| {
          (wire_type(block) == Some(BlockType::Text))
            .then_some(block.get("text").and_then(JsonValue::as_str))
            .flatten()
            .filter(|text| !text.trim().is_empty())
        })
        .or_else(|| {
          blocks
            .iter()
            .any(|block| wire_type(block) == Some(BlockType::Image))
            .then_some("")
        }),
      _ => None,
    })
    .unwrap_or("")
}

/// Replace the billing block's `cch=00000` in the serialized `body` with
/// the attestation: the low 20 bits of XXH64 over the body as serialized
/// (placeholder in place), as five hex digits. A body without a billing
/// block opening `system` is left untouched.
pub(crate) fn patch_cch(body: &mut [u8]) {
  let Some(marker) = find(body, BILLING_SYSTEM_MARKER, 0) else {
    return;
  };
  let from = marker + BILLING_SYSTEM_MARKER.len();
  let Some(at) = find(body, CCH_PLACEHOLDER, from).filter(|&at| at - from <= CCH_SEARCH_WINDOW)
  else {
    return;
  };
  let hash = twox_hash::XxHash64::oneshot(CCH_SEED, body) & 0xf_ffff;
  let digits = format!("{hash:05x}");
  let start = at + "cch=".len();
  body[start..start + 5].copy_from_slice(digits.as_bytes());
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
  haystack
    .get(from..)?
    .windows(needle.len())
    .position(|window| window == needle)
    .map(|position| position + from)
}

#[cfg(test)]
#[path = "billing_tests.rs"]
mod tests;
