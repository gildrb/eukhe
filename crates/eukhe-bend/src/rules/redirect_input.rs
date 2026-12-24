use crate::wire::{Reader, WireError, Writer};
use crate::{expect_core, Entry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
  MissingCode,
  StateMismatch,
  Provider {
    error: String,
    description: Option<String>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pasted {
  pub code: String,
  pub state: Option<String>,
}

const CLEAN: u32 = 0;
const PARSE: u32 = 1;
const VERIFY: u32 = 2;
const TEXT: u32 = 3;
const NOTICE: u32 = 4;

#[must_use]
pub fn clean(text: &str) -> String {
  Entry::RedirectInput.evaluate(Writer::new().tag(CLEAN).str(text), crate::wire::read_string)
}

/// # Errors
pub fn parse(text: &str) -> Result<Pasted, Fail> {
  Entry::RedirectInput.evaluate(Writer::new().tag(PARSE).str(text), read_answer)
}

/// # Errors
pub fn verify(code: &str, state: Option<&str>, expected: &str) -> Result<(String, String), Fail> {
  let mut writer = Writer::new();
  writer.tag(VERIFY).str(code);
  writer.optional(state, Writer::str);
  let Pasted { code, state } = Entry::RedirectInput.evaluate(writer.str(expected), read_answer)?;
  let state = expect_core(
    Entry::RedirectInput,
    state.ok_or(WireError::malformed("a verified state")),
  );
  Ok((code, state))
}

#[must_use]
pub fn text(fail: &Fail) -> String {
  let mut writer = Writer::new();
  writer.tag(TEXT);
  match fail {
    Fail::MissingCode => writer.tag(0),
    Fail::StateMismatch => writer.tag(1),
    Fail::Provider { error, description } => {
      writer.tag(2).str(error);
      writer.optional(description.as_deref(), Writer::str)
    }
  };
  Entry::RedirectInput.evaluate(&mut writer, crate::wire::read_string)
}

#[must_use]
pub fn notice(error: &str) -> String {
  Entry::RedirectInput.evaluate(
    Writer::new().tag(NOTICE).str(error),
    crate::wire::read_string,
  )
}

fn read_answer(reader: &mut Reader<'_>) -> Result<Result<Pasted, Fail>, WireError> {
  Ok(if reader.tag_of(2, "a paste answer")? == 0 {
    Ok(Pasted {
      code: reader.str()?.to_string(),
      state: crate::wire::read_optional_string(reader)?,
    })
  } else {
    Err(match reader.tag_of(3, "a paste failure")? {
      0 => Fail::MissingCode,
      1 => Fail::StateMismatch,
      _ => Fail::Provider {
        error: reader.str()?.to_string(),
        description: crate::wire::read_optional_string(reader)?,
      },
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;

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
}
