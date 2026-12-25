use std::path::Path;

use super::KinView;

/// A view of the agent stored at `sender` over a root with two
/// children, `a` and `b`, and `a`'s child `c`.
fn view(sender: &str) -> KinView {
  let edge = |child: &str, parent: &str| (child.to_owned(), parent.to_owned());
  KinView {
    sender: sender.to_owned(),
    edges: vec![
      edge("/s/a", "/s/root"),
      edge("/s/b", "/s/root"),
      edge("/s/c", "/s/a"),
    ],
  }
}

/// The regression: a sibling (and a grandparent, and itself) is
/// refused; the parent and an own child are admitted.
#[test]
fn only_the_parent_and_own_children_are_admitted() {
  let refusal = |target: &str| {
    Err(format!(
      "Cannot message {target}: agents message only their parent and their own children"
    ))
  };
  let admit = |sender: &str, target: &str| view(sender).admit(Some(Path::new(target)), "w", target);
  assert_eq!(
    [
      admit("/s/a", "/s/root"),
      admit("/s/a", "/s/c"),
      admit("/s/root", "/s/b"),
      admit("/s/a", "/s/b"),
      admit("/s/c", "/s/root"),
    ],
    [Ok(()), Ok(()), Ok(()), refusal("/s/b"), refusal("/s/root")]
  );
  assert_eq!(
    admit("/s/a", "/s/a"),
    Err("Cannot message /s/a: an agent cannot message itself".to_owned())
  );
}
