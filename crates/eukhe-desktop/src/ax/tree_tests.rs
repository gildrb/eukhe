use super::*;
use crate::ax::fake::{props, FakeTree};
use crate::control::CancelSource;
use crate::geometry::GlobalRect;
use crate::types::{Pid, WindowId};

fn window() -> Window {
  Window {
    id: WindowId::new("7"),
    title: "Notes".to_owned(),
    app: "TextEdit".to_owned(),
    pid: Some(Pid(1)),
    bounds: GlobalRect {
      x: 0,
      y: 0,
      width: 800,
      height: 600,
    },
    focus: Focus::Focused,
  }
}

/// window > group > [button "Save", text area with a value, unnamed
/// group > image] and a disabled checkbox.
fn tree() -> FakeTree {
  let mut tree = FakeTree {
    root: 1,
    ..FakeTree::default()
  };
  tree.add(1, props(Role::Window, "Notes"), &[2, 6]);
  tree.add(2, props(Role::Group, ""), &[3, 4, 5]);
  let mut save = props(Role::Button, "Save");
  save.actions = vec!["AXPress".to_owned(), "AXShowMenu".to_owned()];
  tree.add(3, save, &[]);
  let mut text = props(Role::TextArea, "");
  text.value = Some("line one\nline \"two\"".to_owned());
  text.focus = Focus::Focused;
  tree.add(4, text, &[]);
  tree.add(5, props(Role::Group, ""), &[8]);
  tree.add(8, props(Role::Image, ""), &[]);
  let mut check = props(Role::CheckBox, "Wrap");
  check.availability = Availability::Disabled;
  check.selection = Selection::Selected;
  tree.add(6, check, &[]);
  tree
}

fn print(tree: &mut FakeTree, registry: &mut Registry<u64>, names: ActionNames) -> Tree {
  let source = CancelSource::default();
  snapshot(
    tree,
    registry,
    &window(),
    &TreeOptions::default(),
    names,
    &source.token(),
  )
  .unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn the_tree_prints_one_line_per_kept_element() {
  let mut registry = Registry::default();
  assert_eq!(
    print(&mut tree(), &mut registry, ActionNames::Ax),
    Tree {
      text: [
        "- window \"Notes\" [ref=e1] app=TextEdit (focused)",
        "  - group [ref=e2]",
        "    - button \"Save\" [ref=e3]",
        "    - textarea [ref=e4]: \"line one\\nline \\\"two\\\"\" (focused)",
        "  - checkbox \"Wrap\" [ref=e5] (disabled) (selected)",
      ]
      .join("\n"),
      nodes: 5,
      truncation: Truncation::Complete,
    }
  );
}

#[test]
fn a_second_observation_keeps_the_refs() {
  let mut registry = Registry::default();
  let mut fake = tree();
  let first = print(&mut fake, &mut registry, ActionNames::Hidden);
  let second = print(&mut fake, &mut registry, ActionNames::Hidden);
  assert_eq!(first, second);
}

#[test]
fn limits_truncate_the_tree() {
  let mut registry = Registry::default();
  let source = CancelSource::default();
  let options = TreeOptions {
    max_nodes: Some(3),
    ..TreeOptions::default()
  };
  let printed = snapshot(
    &mut tree(),
    &mut registry,
    &window(),
    &options,
    ActionNames::Hidden,
    &source.token(),
  )
  .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(
    printed,
    Tree {
      text: [
        "- window \"Notes\" [ref=e1] app=TextEdit (focused)",
        "  - button \"Save\" [ref=e2]",
        "… truncated (3 nodes)",
      ]
      .join("\n"),
      nodes: 2,
      truncation: Truncation::Truncated,
    }
  );
}

#[test]
fn a_child_the_app_destroyed_mid_walk_is_skipped_and_counted() {
  let mut registry = Registry::default();
  let mut fake = tree();
  fake.gone.insert(2);
  assert_eq!(
    print(&mut fake, &mut registry, ActionNames::Hidden).text,
    [
      "- window \"Notes\" [ref=e1] app=TextEdit (focused)",
      "  - checkbox \"Wrap\" [ref=e2] (disabled) (selected)",
      "… skipped 1 unreadable nodes",
    ]
    .join("\n")
  );
}

#[test]
fn lines_list_only_the_actions_a_role_does_not_imply() {
  let mut slider = props(Role::Slider, "Volume");
  slider.actions = [
    "AXIncrement",
    "AXDecrement",
    "AXIncrement",
    "AXScrollToVisible",
    "AXCustom\nline",
    "Name:Custom",
  ]
  .map(str::to_owned)
  .to_vec();
  let names: Vec<String> = shown_actions(&slider, ActionNames::Ax)
    .into_iter()
    .map(|action| action.name)
    .collect();
  assert_eq!(names, ["increment", "decrement"]);
  assert_eq!(shown_actions(&slider, ActionNames::Hidden).len(), 0);
}

#[test]
fn long_values_are_cut_with_the_count_of_hidden_characters() {
  let mut line = String::new();
  write_quoted(&mut line, &"x".repeat(SHOWN_CHARS + 14_230))
    .unwrap_or_else(|error| panic!("{error}"));
  assert!(line.ends_with("\"… (+14,230 chars)"), "{line}");
  let mut label = String::new();
  write_quoted_label(&mut label, "a\u{1b}b").unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(label, "\"a\\u001bb\"");
}

#[test]
fn find_matches_role_title_and_value() {
  let mut registry = Registry::default();
  let source = CancelSource::default();
  let found = query(
    &mut tree(),
    &mut registry,
    &window(),
    &FindQuery {
      role: Some("Check Box".to_owned()),
      ..FindQuery::default()
    },
    &source.token(),
  )
  .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(
    found
      .iter()
      .map(|node| node.title.as_deref())
      .collect::<Vec<_>>(),
    [Some("Wrap")]
  );
}
