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
  // A second close of the handle is left alone.
  super::ffi::close(handle);
  // The slot is reused under a new generation; the old handle stays stale.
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
