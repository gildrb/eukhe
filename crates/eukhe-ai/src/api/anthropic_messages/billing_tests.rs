use serde_json::json;

use super::*;

/// Golden values from omp's wire capture and SHA-256 of the sampled
/// characters: omp sent `cc_version=2.1.280.096` for a first user turn
/// opening `<system-reminder>\nToday`.
#[test]
fn the_billing_header_carries_the_fingerprinted_version_and_the_placeholder() {
  assert_eq!(
    billing_header("<system-reminder>\nToday: 2026-11-02", "2.1.280"),
    "x-anthropic-billing-header: cc_version=2.1.280.096; cc_entrypoint=cli; cch=00000;"
  );
  // UTF-16 indexes 4, 7, 20 sample "ows".
  assert_eq!(
    billing_header("Hello, world! This is a test", "2.1.280"),
    "x-anthropic-billing-header: cc_version=2.1.280.bef; cc_entrypoint=cli; cch=00000;"
  );
  // A short text samples "0" past its end.
  assert_eq!(
    billing_header("", "2.1.280"),
    "x-anthropic-billing-header: cc_version=2.1.280.d7b; cc_entrypoint=cli; cch=00000;"
  );
}

#[test]
fn the_first_user_text_skips_non_user_turns_and_blank_blocks() {
  let messages = [
    json!({ "role": "assistant", "content": "ignored" }),
    json!({ "role": "user", "content": [
                { "type": "text", "text": "  " },
                { "type": "text", "text": "first" },
            ] }),
    json!({ "role": "user", "content": "second" }),
  ];
  assert_eq!(first_user_text(&messages), "first");
  let image_first = [
    json!({ "role": "user", "content": [{ "type": "image", "source": {} }] }),
    json!({ "role": "user", "content": "later" }),
  ];
  assert_eq!(first_user_text(&image_first), "");
  assert_eq!(first_user_text(&[]), "");
}

/// Golden attestation: XXH64 (seed `0x4d659218e32a3268`) of the body
/// below, low 20 bits, computed independently (python `xxhash`); the
/// same computation reproduced omp's wire `cch`.
#[test]
fn patch_cch_attests_the_body_with_the_placeholder_in_place() {
  let body = r#"{"model":"m","messages":[{"role":"user","content":"cch=00000"}],"system":[{"type":"text","text":"x-anthropic-billing-header: cc_version=2.1.280.abc; cc_entrypoint=cli; cch=00000;"}]}"#;
  let mut patched = body.as_bytes().to_vec();
  patch_cch(&mut patched);
  let patched = String::from_utf8(patched).expect("utf-8");
  assert_eq!(
    patched,
    body.replace(
      "cc_entrypoint=cli; cch=00000;",
      "cc_entrypoint=cli; cch=f9843;"
    ),
    "only the system block's placeholder changes"
  );
}

#[test]
fn patch_cch_leaves_a_body_without_a_billing_block_untouched() {
  let body = br#"{"messages":[{"role":"user","content":"cch=00000"}],"system":[{"type":"text","text":"hi"}]}"#;
  let mut patched = body.to_vec();
  patch_cch(&mut patched);
  assert_eq!(patched, body);
}
