use super::{expand, Presses};
use eukhe_types::cvar::{Aliases, Binds, Command, ExpandError};

fn set(id: &str, value: &str) -> Command {
  Command::Set {
    id: id.to_owned(),
    value: value.to_owned(),
  }
}

fn run(alias: &str) -> Command {
  Command::Run {
    alias: alias.to_owned(),
  }
}

/// The glue the laws do not see: names and commands map to the model's
/// numbers and back (the rule itself is pinned by `laws/cvar/` S4).
#[test]
fn names_and_commands_cross_the_core_and_back() {
  let mut aliases = Aliases::default();
  aliases.define("a".to_owned(), vec![set("x", "1"), run("b")]);
  aliases.define(
    "b".to_owned(),
    vec![Command::Action {
      id: "app.clear".to_owned(),
    }],
  );
  aliases.define("loop".to_owned(), vec![run("loop")]);
  assert_eq!(
    [
      expand(&[run("a"), set("z", "é 3")], &aliases),
      expand(&[run("loop")], &aliases),
      expand(&[set("q", "1"), run("missing"), run("loop")], &aliases),
    ],
    [
      Ok(vec![
        set("x", "1"),
        Command::Action {
          id: "app.clear".to_owned()
        },
        set("z", "é 3"),
      ]),
      Err(ExpandError::Cycle {
        alias: "loop".to_owned()
      }),
      Err(ExpandError::Unknown {
        alias: "missing".to_owned()
      }),
    ]
  );
  let mut binds = Binds::default();
  binds.push("f1".to_owned(), vec![run("a")]);
  binds.push("f1".to_owned(), vec![set("ignored", "1")]);
  binds.push("f2".to_owned(), vec![run("gone")]);
  let presses = Presses::new(&binds, &aliases);
  assert_eq!(
    [
      presses.press("f1"),
      presses.press("f2"),
      presses.press("f9")
    ],
    [
      expand(&[run("a")], &aliases),
      Err(ExpandError::Unknown {
        alias: "gone".to_owned()
      }),
      Ok(Vec::new()),
    ]
  );
}
