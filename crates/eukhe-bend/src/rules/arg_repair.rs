use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::wire::{Reader, WireError, Writer};
use crate::{expect_core, Entry};

pub const SPELL_MAX: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prop<'a> {
  pub name: &'a str,
  pub kind: Option<&'a str>,
  pub items: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub struct Schema<P> {
  pub props: P,
  pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct Dialect<A, R> {
  pub aliases: A,
  pub refused: R,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Container {
  #[default]
  Plain,
  Brace(Option<JsonObject>),
  Bracket(Option<Vec<JsonValue>>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
  pub number: Option<JsonValue>,
  pub container: Container,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
  pub key: String,
  pub plain: Option<String>,
  pub value: JsonValue,
  pub reading: Reading,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
  Alias {
    from: String,
    to: String,
  },
  Coercion {
    key: String,
    from: JsonValue,
    to: JsonValue,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
  Refused {
    key: String,
    hint: String,
  },
  Unknown {
    key: String,
    valid: Vec<String>,
  },
  Ambiguous {
    canonical: String,
    first: String,
    key: String,
  },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
  Repaired {
    arguments: JsonObject,
    records: Vec<Record>,
  },
  Rejected(Refusal),
}

/// # Errors
pub fn repair<'a, P, A, R>(
  schema: Schema<P>,
  dialect: Dialect<A, R>,
  args: Vec<Arg>,
) -> Result<Verdict, WireError>
where
  P: ExactSizeIterator<Item = Prop<'a>>,
  A: ExactSizeIterator<Item = (&'a str, &'a str)>,
  R: ExactSizeIterator<Item = (&'a str, &'a str)>,
{
  let mut writer = Writer::new();
  request(&mut writer, schema, dialect, &args);
  Ok(expect_core(
    Entry::ArgRepair,
    Entry::ArgRepair.query(&mut writer, |reader| decide(reader, args)),
  ))
}

fn request<'a, P, A, R>(
  writer: &mut Writer,
  schema: Schema<P>,
  dialect: Dialect<A, R>,
  args: &[Arg],
) where
  P: ExactSizeIterator<Item = Prop<'a>>,
  A: ExactSizeIterator<Item = (&'a str, &'a str)>,
  R: ExactSizeIterator<Item = (&'a str, &'a str)>,
{
  writer.count(schema.props.len());
  for prop in schema.props {
    writer.str(prop.name);
    writer.optional(prop.kind, Writer::str);
    writer.optional(prop.items, Writer::str);
  }
  writer.bool(schema.closed);
  put_pairs(writer, dialect.aliases);
  put_pairs(writer, dialect.refused);
  writer.list(args, |w, arg| {
    w.str(&arg.key);
    w.optional(arg.plain.as_deref(), Writer::str);
    put_value(w, &arg.value, &arg.reading);
  });
}

fn put_pairs<'a>(writer: &mut Writer, pairs: impl ExactSizeIterator<Item = (&'a str, &'a str)>) {
  writer.count(pairs.len());
  for (key, text) in pairs {
    writer.str(key).str(text);
  }
}

fn put_value(writer: &mut Writer, value: &JsonValue, reading: &Reading) {
  match value {
    JsonValue::Null => {
      writer.tag(0);
    }
    JsonValue::Bool(b) => {
      writer.tag(1).bool(*b);
    }
    JsonValue::Number(number) => {
      writer.tag(2).str(&number.to_string());
    }
    JsonValue::String(text) => {
      writer.tag(3);
      let short = text.chars().nth(SPELL_MAX).is_none();
      writer.optional(short.then_some(text.as_str()), Writer::str);
      writer.optional(reading.number.as_ref(), |writer, number| {
        writer.str(&number.to_string())
      });
      match &reading.container {
        Container::Plain => writer.tag(0),
        Container::Brace(object) => writer.tag(1).bool(object.is_some()),
        Container::Bracket(array) => writer.tag(2).bool(array.is_some()),
      };
    }
    JsonValue::Array(_) => {
      writer.tag(4);
    }
    JsonValue::Object(_) => {
      writer.tag(5);
    }
  }
}

enum To {
  Value(JsonValue),
  One,
  Object,
  Array,
}

fn decide(reader: &mut Reader<'_>, args: Vec<Arg>) -> Result<Verdict, WireError> {
  let verdict = if reader.tag_of(2, "an argument repair verdict")? == 0 {
    reader.exact_count(args.len(), "one out per sent argument")?;
    let mut arguments = JsonObject::new();
    let mut coerced = Vec::new();
    for Arg { value, reading, .. } in args {
      let key = reader.str()?.to_owned();
      let value = if reader.maybe()? {
        let to = materialize(read_to(reader)?, &value, reading.container)?;
        coerced.push((key.clone(), value, to.clone()));
        to
      } else {
        value
      };
      arguments.insert(key, value);
    }
    let records = reader.list(|reader| {
      Ok(if reader.tag_of(2, "an argument repair record")? == 0 {
        Record::Alias {
          from: reader.str()?.to_owned(),
          to: reader.str()?.to_owned(),
        }
      } else {
        let name = reader.str()?;
        let at = coerced
          .iter()
          .position(|(key, _, _)| key == name)
          .ok_or_else(|| WireError::malformed("the name of a value read"))?;
        let (key, from, to) = coerced.swap_remove(at);
        Record::Coercion { key, from, to }
      })
    })?;
    Verdict::Repaired { arguments, records }
  } else {
    Verdict::Rejected(match reader.tag_of(3, "an argument refusal")? {
      0 => Refusal::Refused {
        key: reader.str()?.to_owned(),
        hint: reader.str()?.to_owned(),
      },
      1 => {
        let key = reader.str()?.to_owned();
        let valid = reader.list(crate::wire::read_string)?;
        Refusal::Unknown { key, valid }
      }
      _ => Refusal::Ambiguous {
        canonical: reader.str()?.to_owned(),
        first: reader.str()?.to_owned(),
        key: reader.str()?.to_owned(),
      },
    })
  };
  Ok(verdict)
}

fn read_to(reader: &mut Reader<'_>) -> Result<To, WireError> {
  Ok(
    match reader.tag_of(6, "a value read as the declared type")? {
      0 => To::Value(JsonValue::Bool(reader.bool()?)),
      1 => {
        let number: JsonValue = reader
          .str()?
          .parse()
          .map_err(|_| WireError::malformed("the JSON text of a number"))?;
        if !number.is_number() {
          return Err(WireError::malformed("the JSON text of a number"));
        }
        To::Value(number)
      }
      2 => To::Value(JsonValue::String(reader.str()?.to_owned())),
      3 => To::One,
      4 => To::Object,
      _ => To::Array,
    },
  )
}

fn materialize(to: To, sent: &JsonValue, container: Container) -> Result<JsonValue, WireError> {
  match (to, container) {
    (To::Value(value), _) => Ok(value),
    (To::One, _) => Ok(JsonValue::Array(vec![sent.clone()])),
    (To::Object, Container::Brace(Some(object))) => Ok(JsonValue::Object(object)),
    (To::Array, Container::Bracket(Some(array))) => Ok(JsonValue::Array(array)),
    (To::Object | To::Array, Container::Plain | Container::Brace(_) | Container::Bracket(_)) => {
      Err(WireError::malformed("a container the sent string reads as"))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn text(value: &str) -> JsonValue {
    JsonValue::String(value.to_owned())
  }

  fn arg(key: &str, value: JsonValue) -> Arg {
    Arg {
      key: key.to_owned(),
      plain: None,
      value,
      reading: Reading::default(),
    }
  }

  fn decide(args: Vec<Arg>) -> Verdict {
    let props = [
      Prop {
        name: "on",
        kind: Some("boolean"),
        items: None,
      },
      Prop {
        name: "paths",
        kind: Some("array"),
        items: Some("string"),
      },
    ];
    repair(
      Schema {
        props: props.into_iter(),
        closed: true,
      },
      Dialect {
        aliases: [("dirs", "paths")].into_iter(),
        refused: [].into_iter(),
      },
      args,
    )
    .unwrap()
  }

  #[test]
  fn the_core_reads_spellings_up_to_spell_max() {
    let padded = format!("{}yes", " ".repeat(SPELL_MAX - 3));
    let long = format!("{}yes", " ".repeat(SPELL_MAX - 2));
    assert_eq!(
      decide(vec![arg("on", text(&padded)), arg("dirs", text("src"))]),
      Verdict::Repaired {
        arguments: JsonObject::from_iter([
          ("on".to_owned(), JsonValue::Bool(true)),
          ("paths".to_owned(), JsonValue::Array(vec![text("src")])),
        ]),
        records: vec![
          Record::Coercion {
            key: "on".to_owned(),
            from: text(&padded),
            to: JsonValue::Bool(true),
          },
          Record::Alias {
            from: "dirs".to_owned(),
            to: "paths".to_owned(),
          },
          Record::Coercion {
            key: "paths".to_owned(),
            from: text("src"),
            to: JsonValue::Array(vec![text("src")]),
          },
        ],
      }
    );
    assert_eq!(
      decide(vec![arg("on", text(&long))]),
      Verdict::Repaired {
        arguments: JsonObject::from_iter([("on".to_owned(), text(&long))]),
        records: Vec::new(),
      }
    );
    assert_eq!(
      decide(vec![arg("off", JsonValue::Null)]),
      Verdict::Rejected(Refusal::Unknown {
        key: "off".to_owned(),
        valid: vec!["on".to_owned(), "paths".to_owned()],
      })
    );
  }

  #[test]
  fn an_alias_is_admitted_as_its_canonical_name_sent() {
    let command = [Prop {
      name: "command",
      kind: Some("string"),
      items: None,
    }];
    assert_eq!(
      repair(
        Schema {
          props: command.into_iter(),
          closed: true,
        },
        Dialect {
          aliases: [("file_path", "path")].into_iter(),
          refused: [].into_iter(),
        },
        vec![arg("file_path", text("a.rs"))],
      )
      .unwrap(),
      Verdict::Rejected(Refusal::Unknown {
        key: "path".to_owned(),
        valid: vec!["command".to_owned()],
      })
    );
    let old_string = [Prop {
      name: "old_string",
      kind: None,
      items: None,
    }];
    assert_eq!(
      repair(
        Schema {
          props: old_string.into_iter(),
          closed: true,
        },
        Dialect {
          aliases: [("old_str", "old_string")].into_iter(),
          refused: [("old_string", "send a hashline patch")].into_iter(),
        },
        vec![arg("old_str", text("x"))],
      )
      .unwrap(),
      Verdict::Rejected(Refusal::Refused {
        key: "old_string".to_owned(),
        hint: "send a hashline patch".to_owned(),
      })
    );
  }
}
