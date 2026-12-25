use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;

/// What the hand-back does with one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
  /// The parent's content stays. `taken`: both changed the path to the
  /// same content, so the child's change is in the parent already.
  Keep { taken: bool },
  /// Both changed the path differently: the parent's content stays and
  /// the path is a conflict.
  Clash,
  /// Only the child changed the path, to a file: the child's file goes
  /// in, unless its place in the parent is blocked (then a conflict).
  Take,
  /// Only the child changed the path, by removing it: the parent's goes.
  Drop,
}

/// The plan of a path whose parent, base and child contents are these.
pub(super) fn plan<T: PartialEq>(parent: Option<&T>, base: Option<&T>, child: Option<&T>) -> Plan {
  let contents = [parent, base, child];
  let mut request = Writer::new();
  for (index, content) in contents.iter().enumerate() {
    if let Some(content) = content {
      {
        let first = contents[..index]
          .iter()
          .position(|earlier| *earlier == Some(*content))
          .unwrap_or(index);
        request.some().nat(first as u64)
      }
    } else {
      request.none()
    };
  }
  Entry::Sandbox.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(4, "a hand-back plan")? {
      0 => Plan::Keep {
        taken: reader.bool()?,
      },
      1 => Plan::Clash,
      2 => Plan::Take,
      // `tag_of` answers a tag below 4: this is 3.
      _ => Plan::Drop,
    })
  })
}
