use super::*;

#[test]
fn bedrock_and_gateway_ids_keep_their_lineage() {
  let target = Target::new(ModelRef {
    id: "us.anthropic.claude-opus-4-7-v1:0",
    provider: "amazon-bedrock",
    api: "bedrock-converse-stream",
  });
  assert_eq!(target.identity.class, "anthropic");
  assert_eq!(target.identity.family, Some("opus"));
  assert_eq!(target.identity.revision, Some([4, 7, 0]));
}
