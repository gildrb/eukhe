use crate::wire::Writer;
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopper {
  Agent,
  User,
  Interrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Drop,
  Wake,
}

#[must_use]
pub fn notice(stopped_by: Option<Stopper>, taken: bool) -> Notice {
  let tag = match stopped_by {
    None => 0,
    Some(Stopper::Agent) => 1,
    Some(Stopper::User) => 2,
    Some(Stopper::Interrupt) => 3,
  };
  Entry::JobNotice.evaluate(Writer::new().tag(tag).bool(taken), |reader| {
    reader.choice("a job notice", &[Notice::Drop, Notice::Wake])
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_wakes_only_on_news() {
    let stoppers = [
      None,
      Some(Stopper::Agent),
      Some(Stopper::User),
      Some(Stopper::Interrupt),
    ];
    let table: Vec<(Option<Stopper>, bool, Notice)> = [false, true]
      .into_iter()
      .flat_map(|taken| stoppers.map(|by| (by, taken, notice(by, taken))))
      .collect();
    assert_eq!(
      table,
      vec![
        (None, false, Notice::Wake),
        (Some(Stopper::Agent), false, Notice::Drop),
        (Some(Stopper::User), false, Notice::Wake),
        (Some(Stopper::Interrupt), false, Notice::Wake),
        (None, true, Notice::Drop),
        (Some(Stopper::Agent), true, Notice::Drop),
        (Some(Stopper::User), true, Notice::Drop),
        (Some(Stopper::Interrupt), true, Notice::Drop),
      ]
    );
  }
}
