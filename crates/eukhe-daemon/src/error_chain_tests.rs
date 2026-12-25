use super::ErrorChain;

#[derive(Debug, thiserror::Error)]
#[error("outer")]
struct Outer(#[source] std::io::Error);

#[test]
fn renders_like_anyhow_alternate() {
  let error = Outer(std::io::Error::other("inner"));
  let expected = format!(
    "{:#}",
    anyhow::Error::new(Outer(std::io::Error::other("inner")))
  );
  assert_eq!(ErrorChain(&error).to_string(), expected);
}
