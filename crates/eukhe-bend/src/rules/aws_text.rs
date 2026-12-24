use crate::wire::{read_optional_string, read_string, Writer};
use crate::Entry;

pub const PARTITIONS: [&str; 8] = [
  "aws",
  "aws-cn",
  "aws-eusc",
  "aws-iso",
  "aws-iso-b",
  "aws-iso-e",
  "aws-iso-f",
  "aws-us-gov",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base64 {
  Valid,
  BadPadding,
  Invalid,
}

#[must_use]
pub fn partition(region: &str) -> Option<usize> {
  let mut request = Writer::new();
  request.tag(0).prefix(region);
  index_answer(&mut request, 8)
}

#[must_use]
pub fn request_id_header(names: &[&str]) -> Option<usize> {
  let mut request = Writer::new();
  request.tag(1).count(names.len());
  for name in names {
    request.prefix(name);
  }
  let below = u32::try_from(names.len()).unwrap_or(u32::MAX);
  index_answer(&mut request, below)
}

#[must_use]
pub fn base64(text: &str) -> Base64 {
  let mut request = Writer::new();
  request.tag(2).chunks(text);
  Entry::AwsText.evaluate(&mut request, |reader| {
    reader.choice(
      "a base64 verdict",
      &[Base64::Valid, Base64::BadPadding, Base64::Invalid],
    )
  })
}

#[must_use]
pub fn endpoint_region(host: &str) -> Option<String> {
  let mut request = Writer::new();
  request.tag(3).prefix(host);
  Entry::AwsText.evaluate(&mut request, read_optional_string)
}

#[must_use]
pub fn arn_region(id: &str) -> Option<String> {
  let mut request = Writer::new();
  request.tag(4).prefix(id);
  Entry::AwsText.evaluate(&mut request, read_optional_string)
}

#[must_use]
pub fn without_fips(region: &str) -> String {
  let mut request = Writer::new();
  request.tag(5).prefix(region);
  Entry::AwsText.evaluate(&mut request, read_string)
}

fn index_answer(request: &mut Writer, below: u32) -> Option<usize> {
  Entry::AwsText.evaluate(request, |reader| {
    reader.optional(|r| Ok(r.tag_of(below, "an index")? as usize))
  })
}

#[cfg(test)]
mod tests {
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
}
