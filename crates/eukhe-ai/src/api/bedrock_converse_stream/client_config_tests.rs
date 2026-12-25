use super::{get_standard_bedrock_endpoint_region, should_use_explicit_bedrock_endpoint};

#[test]
fn empty_base_url_uses_the_explicit_endpoint() {
  let endpoint_region = get_standard_bedrock_endpoint_region("");
  assert_eq!(endpoint_region, None);
  assert!(should_use_explicit_bedrock_endpoint(
    endpoint_region.as_deref(),
    None,
    false,
  ));
}
