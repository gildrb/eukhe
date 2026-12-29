use super::*;

/// The answers come from the compiled core: a wrapped address with a
/// percent-encoded code, an OAuth error, the state check and a notice.
#[test]
fn the_core_reads_a_pasted_redirect() {
  assert_eq!(
    parse(" \"http://localhost:1/cb?code=a%2Bb%20c&state=s\"\n"),
    Ok(Pasted {
      code: "a+b c".to_string(),
      state: Some("s".to_string()),
    })
  );
  assert_eq!(
    parse("error=access_denied&error_description=no+way"),
    Err(Fail::Provider {
      error: "access_denied".to_string(),
      description: Some("no way".to_string()),
    })
  );
  assert_eq!(verify("c", Some("s"), "t"), Err(Fail::StateMismatch));
  assert_eq!(
    verify("c", None, "t"),
    Ok(("c".to_string(), "t".to_string()))
  );
  assert_eq!(
            notice(" 400. "),
            "Login did not complete: 400. Paste the address again, or open the login link again and sign in."
        );
}
