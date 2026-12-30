use super::*;

#[test]
fn the_core_reads_regions_and_headers() {
  assert_eq!(
    [
      partition("us-east-1"),
      partition("us-gov-west-1"),
      partition("eusc-de-east-1"),
      partition("us-isob-east-1"),
      partition("us-east"),
      partition("moon-base-1"),
    ],
    [Some(0), Some(7), Some(2), Some(4), None, None]
  );
  assert_eq!(
    request_id_header(&["x-request-id", "x-amzn-requestid", "x-amz-request-id"]),
    Some(1)
  );
  assert_eq!(request_id_header(&["content-type"]), None);
}

#[test]
fn the_core_reads_base64_and_endpoints() {
  assert_eq!(
    [
      base64("QUJD"),
      base64("QQ=="),
      base64("QUJ"),
      base64("Q=Q="),
      base64("")
    ],
    [
      Base64::Valid,
      Base64::Valid,
      Base64::BadPadding,
      Base64::Invalid,
      Base64::Valid
    ]
  );
  assert_eq!(
    endpoint_region("bedrock-runtime-fips.us-east-1.amazonaws.com").as_deref(),
    Some("us-east-1")
  );
  assert_eq!(endpoint_region("bedrock.us-east-1.amazonaws.com"), None);
  assert_eq!(
    arn_region("arn:aws-cn:bedrock:cn-north-1:123:model/x").as_deref(),
    Some("cn-north-1")
  );
  assert_eq!(arn_region("arn:aws:bedrock:us-east-1"), None);
  assert_eq!(
    [
      without_fips("fips-dkr-us-east-1"),
      without_fips("us-east-1-fips"),
      without_fips("fips-us-fips"),
      without_fips("us-west-2"),
    ],
    ["us-east-1", "us-east-1", "us-fips", "us-west-2"]
  );
}
