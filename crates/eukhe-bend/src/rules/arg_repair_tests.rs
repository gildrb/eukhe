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

/// The core reads a padded boolean and an alias holding a lone string,
/// one record per change; a string past `SPELL_MAX` chars crosses
/// without its text, so it spells no boolean.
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

/// An alias's canonical name is admitted as that name sent would be: a
/// closed schema that does not declare it, or a dialect that refuses
/// it, rejects the call naming the canonical name.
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
