use std::collections::HashMap;

use super::*;

#[derive(Default)]
struct Tree(HashMap<Part, String>);

impl NodeTexts for Tree {
  fn node_text(&self, part: Part) -> Option<&str> {
    self.0.get(&part).map(String::as_str)
  }
}

impl Tree {
  fn build(&mut self, l: u32, i: u64, text: String) {
    self.0.insert(Part { l, i }, text);
  }
}

#[test]
fn placeholders_count_until_built() {
  let mut tree = Tree::default();
  let mut view = View::default();
  view.append(0, &tree);
  assert_eq!(
    (
      view.size(),
      view.settled(1, &tree),
      view.settled(0, &tree),
      view.first_unbuilt(1, &tree),
      view.render(&tree)
    ),
    (
      PLACEHOLDER.len(),
      false,
      true,
      0,
      format!("<chat>\n0+1|{PLACEHOLDER}\n</chat>")
    )
  );
  tree.build(0, 0, "user: hi".to_string());
  view.part_built(Part { l: 0, i: 0 }, &tree);
  assert_eq!(
    (
      view.size(),
      view.settled(1, &tree),
      view.first_unbuilt(1, &tree)
    ),
    ("user: hi".len(), true, 1)
  );
}

/// A request keeps the lines that start before its end, a line that
/// straddles the end whole; settled asks only about those.
#[test]
fn a_request_keeps_and_waits_for_the_lines_before_its_end() {
  let mut tree = Tree::default();
  tree.build(2, 0, "user: first four".to_string());
  let view = View::of(
    vec![
      Part { l: 2, i: 0 },
      Part { l: 0, i: 4 },
      Part { l: 0, i: 5 },
    ],
    &tree,
  );
  assert_eq!(
    (
      view.kept(0),
      view.kept(3),
      view.kept(5),
      view.settled(4, &tree),
      view.settled(5, &tree)
    ),
    (
      &[][..],
      &[Part { l: 2, i: 0 }][..],
      &[Part { l: 2, i: 0 }, Part { l: 0, i: 4 }][..],
      true,
      false
    )
  );
}

#[test]
fn pieces_end_the_marked_piece_at_the_last_whole_block() {
  let view = |lines: usize| {
    let mut text = String::from("<chat>\n");
    for at in 0..lines {
      let _ = writeln!(text, "{at}+1|l{at}");
    }
    text.push_str("</chat>");
    text
  };
  assert_eq!(
    (pieces(&view(3)), pieces(&view(9)), pieces(&view(8))),
    (
      vec![view(3)],
      vec![
        "<chat>\n0+1|l0\n1+1|l1\n2+1|l2\n3+1|l3\n4+1|l4\n5+1|l5\n6+1|l6\n7+1|l7\n".to_string(),
        "8+1|l8\n</chat>".to_string()
      ],
      vec![
        "<chat>\n0+1|l0\n1+1|l1\n2+1|l2\n3+1|l3\n4+1|l4\n5+1|l5\n6+1|l6\n7+1|l7\n".to_string(),
        "</chat>".to_string()
      ]
    )
  );
}

/// A saved view must tile the log from message 0 with real tree nodes;
/// it may stop short of `T` (messages logged after its last save).
#[test]
fn tiled_end_accepts_only_contiguous_tree_nodes() {
  let part = |l, i| Part { l, i };
  assert_eq!(
    [
      tiled_end(&[part(2, 0), part(1, 2), part(0, 6)], 9),
      tiled_end(&[], 3),
      tiled_end(&[part(1, 0), part(0, 3)], 9),
      tiled_end(&[part(1, 0), part(1, 1)], 3),
    ],
    [Some(7), Some(0), None, None]
  );
}

#[test]
fn flatten_turns_every_newline_into_one_space() {
  assert_eq!(flatten("a\r\nb\nc\rd"), "a b c d");
}
