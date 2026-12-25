use super::*;

/// The body, its trim and its cap, and the display string come from
/// the compiled core.
#[test]
fn the_core_shows_the_error() {
  assert_eq!(
    (
      body(
        Probe::Object("{\"x\":1}"),
        Probe::Object(" {\"error\":\"waf\"} "),
        Probe::Nothing,
      ),
      show(&Shown {
        carried: false,
        status: Some("403"),
        body: Some("{\"error\":\"waf\"}"),
        prefix: Some("OpenAI API error"),
        message: "403 status code (no body)",
      }),
      truncate("abcdef", 3),
    ),
    (
      Some("{\"error\":\"waf\"}".to_owned()),
      "OpenAI API error (403): {\"error\":\"waf\"}".to_owned(),
      "abc... [truncated 3 chars]".to_owned(),
    )
  );
}
