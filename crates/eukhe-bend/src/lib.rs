mod entries;
mod ffi;
pub mod rules;
pub mod wire;

pub use entries::Entry;
pub use wire::WireError;

use std::fmt;
use std::string::FromUtf8Error;

#[derive(Debug)]
pub enum CallError {
  Abi,
  StaleHandle,
  OutOfMemory,
  InvalidUtf8(FromUtf8Error),
}

impl fmt::Display for CallError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      CallError::Abi => {
        f.write_str("the compiled Bend core does not match its C shim (make bend-core)")
      }
      CallError::StaleHandle => f.write_str("the Bend stepper state is gone"),
      CallError::OutOfMemory => f.write_str("the Bend stepper table could not grow"),
      CallError::InvalidUtf8(e) => write!(f, "the Bend core replied with invalid UTF-8: {e}"),
    }
  }
}

impl std::error::Error for CallError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      CallError::InvalidUtf8(e) => Some(e),
      CallError::Abi | CallError::StaleHandle | CallError::OutOfMemory => None,
    }
  }
}

#[derive(Debug)]
pub enum Error {
  Call(CallError),
  Wire(WireError),
}

impl fmt::Display for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Error::Call(e) => e.fmt(f),
      Error::Wire(e) => e.fmt(f),
    }
  }
}

impl std::error::Error for Error {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Error::Call(e) => Some(e),
      Error::Wire(e) => Some(e),
    }
  }
}

impl From<CallError> for Error {
  fn from(e: CallError) -> Error {
    Error::Call(e)
  }
}

impl From<WireError> for Error {
  fn from(e: WireError) -> Error {
    Error::Wire(e)
  }
}

/// # Errors
pub fn call(entry: Entry, input: &str) -> Result<String, CallError> {
  ffi::call(entry.id(), input)
}

/// # Panics
pub fn expect_core<T, E: Into<Error>>(entry: Entry, result: Result<T, E>) -> T {
  match result {
    Ok(value) => value,
    Err(error) => {
      let error: Error = error.into();
      panic!("the compiled Bend core failed on entry {entry:?}: {error}")
    }
  }
}

/// # Panics
pub fn decide<T>(
  entry: Entry,
  write: impl FnOnce(&mut wire::Writer),
  read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
) -> T {
  expect_core(entry, entry.try_decide(write, read))
}

fn round_trip<T>(
  request: &mut wire::Writer,
  send: impl FnOnce(&str) -> Result<String, CallError>,
  read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
) -> Result<T, Error> {
  Ok(wire::read_reply(&send(&request.finish()?)?, read)?)
}

impl Entry {
  fn try_decide<T>(
    self,
    write: impl FnOnce(&mut wire::Writer),
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> Result<T, Error> {
    let mut writer = wire::Writer::new();
    write(&mut writer);
    self.query(&mut writer, read)
  }

  /// # Errors
  pub fn query<T>(
    self,
    request: &mut wire::Writer,
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> Result<T, Error> {
    round_trip(request, |input| call(self, input), read)
  }

  /// # Panics
  pub fn evaluate<T>(
    self,
    request: &mut wire::Writer,
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> T {
    expect_core(self, self.query(request, read))
  }
}

#[derive(Debug)]
pub struct Stepper {
  entry: Entry,
  handle: u64,
}

impl Stepper {
  /// # Errors
  pub fn open(entry: Entry, input: &str) -> Result<(Stepper, String), CallError> {
    let (handle, reply) = ffi::open(entry.id(), input)?;
    Ok((Stepper { entry, handle }, reply))
  }

  /// # Errors
  pub fn step(&mut self, input: &str) -> Result<String, CallError> {
    ffi::step(self.handle, input)
  }

  /// # Errors
  pub fn open_with<T>(
    entry: Entry,
    write: impl FnOnce(&mut wire::Writer),
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> Result<(Stepper, T), Error> {
    let mut writer = wire::Writer::new();
    write(&mut writer);
    let (stepper, reply) = Self::open(entry, &writer.finish()?)?;
    Ok((stepper, wire::read_reply(&reply, read)?))
  }

  /// # Panics
  pub fn decide<T>(
    &mut self,
    write: impl FnOnce(&mut wire::Writer),
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> T {
    expect_core(self.entry, self.try_decide(write, read))
  }

  /// # Errors
  pub fn try_decide<T>(
    &mut self,
    write: impl FnOnce(&mut wire::Writer),
    read: impl FnOnce(&mut wire::Reader<'_>) -> Result<T, WireError>,
  ) -> Result<T, Error> {
    let mut writer = wire::Writer::new();
    write(&mut writer);
    round_trip(&mut writer, |input| self.step(input), read)
  }
}

impl Drop for Stepper {
  fn drop(&mut self) {
    ffi::close(self.handle);
  }
}

#[cfg(test)]
mod tests {
  use super::{call, CallError, Entry, Stepper};

  #[test]
  fn echo_round_trips() {
    for text in [
      "hello",
      "",
      "é",
      "naïve café",
      "😀 family: 👨‍👩‍👧",
      "漢字かなカナ",
      "a\nb\tc\0d",
    ] {
      assert_eq!(call(Entry::Echo, text).unwrap(), text);
    }
  }

  #[test]
  fn echo_round_trips_a_large_input() {
    let text = "ação 漢 😀 ".repeat(100_000);
    assert_eq!(call(Entry::Echo, &text).unwrap(), text);
  }

  #[test]
  fn an_unknown_entry_answers_the_error_form() {
    let unknown = Entry::ALL.iter().map(|e| e.id()).max().unwrap() + 1;
    assert_eq!(super::ffi::call(unknown, "x").unwrap(), "E unknown entry");
    let (handle, reply) = super::ffi::open(unknown, "0").unwrap();
    assert_eq!(reply, "E unknown entry");
    assert_eq!(super::ffi::step(handle, "x").unwrap(), "E unknown entry");
    super::ffi::close(handle);
  }

  #[test]
  fn ids_are_the_discriminants() {
    for (i, e) in Entry::ALL.iter().enumerate() {
      assert_eq!(e.id(), *e as u32);
      assert!(Entry::ALL[..i].iter().all(|f| f.id() < e.id()));
    }
  }

  #[test]
  fn concurrent_calls_answer_their_own_input() {
    let threads: Vec<_> = (0..4)
      .map(|t| {
        std::thread::spawn(move || {
          for i in 0..500 {
            let text = format!("thread {t} call {i} ✓");
            assert_eq!(call(Entry::Echo, &text).unwrap(), text);
          }
        })
      })
      .collect();
    for t in threads {
      t.join().unwrap();
    }
  }

  #[test]
  fn a_stepper_keeps_its_state() {
    let (mut st, reply) = Stepper::open(Entry::Echo, "5").unwrap();
    assert_eq!(reply, "5");
    assert_eq!(st.step("é").unwrap(), "6 ");
    assert_eq!(st.step("😀").unwrap(), "7 é");
    assert_eq!(st.step("").unwrap(), "8 😀");
    assert_eq!(st.step("x").unwrap(), "9 ");
  }

  #[test]
  fn a_malformed_open_opens_the_error_state() {
    let (mut st, reply) = Stepper::open(Entry::Echo, "five").unwrap();
    assert!(reply.starts_with("E "), "{reply}");
    let again = st.step("x").unwrap();
    assert!(again.starts_with("E "), "{again}");
  }

  #[test]
  fn steppers_are_independent_across_threads() {
    let threads: Vec<_> = (0..4u32)
      .map(|t| {
        std::thread::spawn(move || {
          let (mut st, _) = Stepper::open(Entry::Echo, &(t * 1000).to_string()).unwrap();
          let mut last = String::new();
          for i in 1..=300u32 {
            let ev = format!("{t}:{i}");
            assert_eq!(st.step(&ev).unwrap(), format!("{} {last}", t * 1000 + i));
            last = ev;
          }
        })
      })
      .collect();
    for t in threads {
      t.join().unwrap();
    }
  }

  #[test]
  fn a_closed_handle_is_stale() {
    let (st, _) = Stepper::open(Entry::Echo, "1").unwrap();
    let handle = st.handle;
    drop(st);
    assert!(matches!(
      super::ffi::step(handle, "x"),
      Err(CallError::StaleHandle)
    ));
    super::ffi::close(handle);
    let (mut again, _) = Stepper::open(Entry::Echo, "2").unwrap();
    assert!(matches!(
      super::ffi::step(handle, "x"),
      Err(CallError::StaleHandle)
    ));
    assert!(matches!(
      super::ffi::step(0, "x"),
      Err(CallError::StaleHandle)
    ));
    assert_eq!(again.step("y").unwrap(), "3 ");
  }
}
