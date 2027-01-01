use super::*;

fn table() -> CommandTable {
  let mut arguments = HashMap::new();
  arguments.insert(
    "workflows size",
    ["small", "medium", "large"]
      .into_iter()
      .map(|size| CompletionItem {
        value: size.to_string(),
        label: size.to_string(),
        description: None,
        argument_hint: None,
        source_tag: None,
        path_row: None,
      })
      .collect(),
  );
  CommandTable::build(
    &crate::input::autocomplete::CombinedAutocompleteProvider::builtin_entries(),
    &arguments,
  )
}

fn path(names: &[&str]) -> Vec<String> {
  names.iter().map(ToString::to_string).collect()
}

/// The laws hold for a well-formed table: every name the registry
/// sends is lowercase, has no space and is not empty.
#[test]
fn the_registry_table_is_well_formed() {
  let table = table();
  for row in &table.rows {
    for name in row.path.iter().chain(&row.aliases) {
      assert!(
        !name.is_empty() && !name.contains(' ') && name.to_lowercase() == *name,
        "{name:?} in {:?}",
        row.path
      );
    }
  }
}

/// The user's bug: `/memory model` ran `/memory` with `model` as its
/// text; it runs the subcommand, and an unknown word runs nothing.
#[test]
fn a_subcommand_runs_itself_never_its_parent() {
  let table = table();
  assert_eq!(
    [
      table.resolve("memory model"),
      table.resolve("memory"),
      table.resolve("memory x"),
      table.resolve("workflows size large"),
      table.resolve("auto memory  model"),
      table.resolve("nothing"),
    ],
    [
      Resolution::Runs {
        path: path(&["memory", "model"]),
        args: String::new()
      },
      Resolution::Runs {
        path: path(&["memory"]),
        args: String::new()
      },
      Resolution::Unknown {
        path: path(&["memory"]),
        word: "x".to_string()
      },
      Resolution::Runs {
        path: path(&["workflows", "size", "large"]),
        args: String::new()
      },
      Resolution::Runs {
        path: path(&["autonomous"]),
        args: "memory  model".to_string()
      },
      Resolution::NoCommand,
    ]
  );
}

/// Rust-encoded tables and lines read back on the Bend side: the menu
/// below `memory` lists exactly its children, by place.
#[test]
fn the_menu_lists_the_children_by_place() {
  let table = table();
  let view = table.place(&path(&["memory", "view"])).unwrap();
  let model = table.place(&path(&["memory", "model"])).unwrap();
  assert_eq!(
    [
      table.menu("memory "),
      table.menu("memory MO"),
      table.menu("mem")
    ],
    [
      PathMenu::Kids {
        path: path(&["memory"]),
        rows: vec![view, model]
      },
      PathMenu::Kids {
        path: path(&["memory"]),
        rows: vec![model]
      },
      PathMenu::Names,
    ]
  );
}

#[test]
fn quit_aliases_and_session_controls_resolve_to_their_owners() {
  let table = table();
  for name in ["quit", "exit", "q"] {
    assert_eq!(
      table.resolve(name),
      Resolution::Runs {
        path: path(&["quit"]),
        args: String::new(),
      }
    );
  }
  for args in ["", "status", "on", "off", "size", "size 1", "size 12"] {
    assert_eq!(
      table.resolve(&format!("swarm {args}")),
      Resolution::Runs {
        path: path(&["swarm"]),
        args: args.to_owned(),
      }
    );
  }
  for name in ["wf", "dynamic-workflow"] {
    assert_eq!(
      table.resolve(&format!("{name} review")),
      Resolution::NoCommand
    );
  }
}
