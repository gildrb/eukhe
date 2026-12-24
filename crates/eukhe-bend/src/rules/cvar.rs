use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_types::cvar::{Aliases, Binds, Command, ExpandError};

use crate::wire::{read_reply, Reader, WireError, Writer};
use crate::{expect_core, Entry, Stepper};

#[derive(Debug, Default)]
struct Opaque {
  names: Vec<String>,
  numbers: HashMap<String, usize>,
  kept: Vec<Command>,
}

impl Opaque {
  fn of(aliases: &Aliases) -> Self {
    let mut opaque = Opaque::default();
    for (name, _) in aliases.iter() {
      opaque.number(name);
    }
    opaque
  }

  fn number(&mut self, name: &str) -> usize {
    if let Some(n) = self.numbers.get(name) {
      return *n;
    }
    let n = self.names.len();
    self.names.push(name.to_owned());
    self.numbers.insert(name.to_owned(), n);
    n
  }

  fn commands(&mut self, w: &mut Writer, commands: &[Command]) {
    w.list(commands, |w, command| match command {
      Command::Run { alias } => {
        let n = self.number(alias);
        w.tag(2).count(n);
      }
      Command::Set { .. }
      | Command::Toggle { .. }
      | Command::Alias { .. }
      | Command::Bind { .. }
      | Command::Action { .. } => {
        w.tag(1).count(self.kept.len());
        self.kept.push(command.clone());
      }
    });
  }

  fn aliases(&mut self, w: &mut Writer, aliases: &Aliases) {
    w.count(aliases.len());
    for (name, body) in aliases.iter() {
      let n = self.number(name);
      w.count(n);
      self.commands(w, body);
    }
  }

  fn name(&self, n: u64) -> Result<String, WireError> {
    usize::try_from(n)
      .ok()
      .and_then(|n| self.names.get(n))
      .cloned()
      .ok_or(WireError::malformed("the number of an alias"))
  }

  fn expansion(&self, r: &mut Reader<'_>) -> Result<Result<Vec<Command>, ExpandError>, WireError> {
    let tag = r.tag_of(3, "an expansion")?;
    Ok(if tag == 0 {
      Ok(r.list(|r| {
        if r.tag_of(4, "a command")? != 1 {
          return Err(WireError::malformed(
            "a command kept aside (an expansion runs no alias)",
          ));
        }
        let i = r.count()?;
        self
          .kept
          .get(i)
          .cloned()
          .ok_or(WireError::malformed("the place of a command kept aside"))
      })?)
    } else if tag == 1 {
      Err(ExpandError::Cycle {
        alias: self.name(r.nat()?)?,
      })
    } else {
      Err(ExpandError::Unknown {
        alias: self.name(r.nat()?)?,
      })
    })
  }
}

/// # Errors
pub fn expand(commands: &[Command], aliases: &Aliases) -> Result<Vec<Command>, ExpandError> {
  let mut opaque = Opaque::of(aliases);
  let mut w = Writer::new();
  opaque.aliases(&mut w, aliases);
  opaque.commands(&mut w, commands);
  expect_core(
    Entry::Cvar,
    Entry::Cvar.query(&mut w, |r| opaque.expansion(r)),
  )
}

#[derive(Debug, Clone)]
pub struct Presses {
  opaque: Arc<Opaque>,
  keys: Arc<HashMap<String, usize>>,
  table: Arc<Mutex<Stepper>>,
}

impl Presses {
  #[must_use]
  pub fn new(binds: &Binds, aliases: &Aliases) -> Self {
    let mut opaque = Opaque::of(aliases);
    let mut keys: HashMap<String, usize> = HashMap::new();
    let opened = Stepper::open_with(
      Entry::Cvar,
      |w| {
        w.count(binds.iter().count());
        for (key, body) in binds.iter() {
          let next = keys.len();
          let n = *keys.entry(key.to_owned()).or_insert(next);
          w.count(n);
          opaque.commands(w, body);
        }
        opaque.aliases(w, aliases);
      },
      |_| Ok(()),
    );
    let (table, ()) = expect_core(Entry::Cvar, opened);
    Presses {
      opaque: Arc::new(opaque),
      keys: Arc::new(keys),
      table: Arc::new(Mutex::new(table)),
    }
  }

  /// # Errors
  pub fn press(&self, key: &str) -> Result<Vec<Command>, ExpandError> {
    let n = self.keys.get(key).copied().unwrap_or(self.keys.len());
    let mut w = Writer::new();
    w.count(n);
    let event = expect_core(Entry::Cvar, w.finish());
    let reply = {
      let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
      expect_core(Entry::Cvar, table.step(&event))
    };
    expect_core(
      Entry::Cvar,
      read_reply(&reply, |r| self.opaque.expansion(r)),
    )
  }
}

#[cfg(test)]
mod tests {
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
}
