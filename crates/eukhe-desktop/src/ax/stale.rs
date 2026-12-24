use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::registry::{ReadKind, RowProof, Uniqueness, WholeWalk};
use super::tree::{walk, Marks, Walk, WalkNode};
use super::{AxRead, Completeness, ElementRef, Registry, Role, WalkBounds};
use crate::control::Token;
use crate::error::Error;
use crate::types::Window;

fn row_print<H>(row: &WalkNode<H>) -> Option<u64> {
  fn add<H>(node: &WalkNode<H>, depth: u32, hasher: &mut DefaultHasher) -> Option<()> {
    depth.hash(hasher);
    node.props.identity?.hash(hasher);
    node
      .children
      .iter()
      .try_for_each(|child| add(child, depth + 1, hasher))
  }
  let mut hasher = DefaultHasher::new();
  add(row, 0, &mut hasher)?;
  Some(hasher.finish())
}

fn rows_of<H>(tree: &WalkNode<H>) -> Vec<(&WalkNode<H>, Option<u64>)> {
  let mut rows = Vec::new();
  let mut stack = vec![tree];
  while let Some(node) = stack.pop() {
    if node.props.role == Role::Row {
      rows.push((node, row_print(node)));
    }
    stack.extend(node.children.iter().rev());
  }
  rows
}

pub(super) fn row_places<H: Clone + Eq + Hash>(
  tree: &WalkNode<H>,
  walk: &WholeWalk<H>,
) -> HashMap<H, RowProof<H>> {
  fn place<H: Clone + Eq + Hash>(
    node: &WalkNode<H>,
    path: &mut Vec<usize>,
    print: u64,
    walk: &WholeWalk<H>,
    places: &mut HashMap<H, RowProof<H>>,
  ) {
    if let Some(identity) = node.props.identity {
      places.insert(
        node.handle.clone(),
        RowProof {
          print,
          path: path.clone(),
          identity,
          walk: walk.clone(),
        },
      );
    }
    for (index, child) in node.children.iter().enumerate() {
      path.push(index);
      place(child, path, print, walk, places);
      path.pop();
    }
  }
  let rows = rows_of(tree);
  let mut counts: HashMap<u64, u32> = HashMap::new();
  for print in rows.iter().filter_map(|(_, print)| *print) {
    *counts.entry(print).or_default() += 1;
  }
  let mut places = HashMap::new();
  for (row, print) in rows {
    if let Some(print) = print.filter(|print| counts.get(print) == Some(&1)) {
      place(row, &mut Vec::new(), print, walk, &mut places);
    }
  }
  places
}

pub(crate) struct WindowRead<H> {
  root: H,
  tree: Option<WalkNode<H>>,
  walk: WholeWalk<H>,
}

fn read_whole<A: AxRead>(
  ax: &mut A,
  window: &Window,
  bounds: &WholeWalk<A::Handle>,
  token: &Token,
) -> Result<Option<WindowRead<A::Handle>>, Error> {
  let root = ax.window_root(window)?;
  if root != bounds.root {
    return Ok(None);
  }
  let (tree, state) = walk(
    ax,
    root.clone(),
    Walk::new(
      token,
      bounds.limits.at_least_find(),
      WalkBounds::Skip,
      Marks::Skip,
    ),
  )?;
  Ok(
    state
      .whole(&root)
      .map(|walk| WindowRead { root, tree, walk }),
  )
}

pub(crate) fn follow_row<A: AxRead>(
  ax: &mut A,
  registry: &mut Registry<A::Handle>,
  window: &Window,
  reference: ElementRef,
  token: &Token,
) -> Result<Option<WindowRead<A::Handle>>, Error> {
  let Some(row) = registry.row(reference).cloned() else {
    return Ok(None);
  };
  let Some(read) = read_whole(ax, window, &row.walk, token)? else {
    return Ok(None);
  };
  let Some(tree) = &read.tree else {
    return Ok(Some(read));
  };
  let rows = rows_of(tree);
  let mut same = rows.iter().filter(|(_, print)| *print == Some(row.print));
  let (Some((copy, _)), None) = (same.next(), same.next()) else {
    return Ok(Some(read));
  };
  let Some(element) = row
    .path
    .iter()
    .try_fold(*copy, |node, &index| node.children.get(index))
    .filter(|element| element.props.identity == Some(row.identity))
  else {
    return Ok(Some(read));
  };
  let handle = element.handle.clone();
  registry.repoint(
    reference,
    handle,
    RowProof {
      walk: read.walk,
      ..row
    },
  );
  Ok(None)
}

pub(crate) fn refind_in<A: AxRead>(
  ax: &mut A,
  registry: &mut Registry<A::Handle>,
  window: &Window,
  reference: ElementRef,
  read: Option<WindowRead<A::Handle>>,
  token: &Token,
) -> Result<Option<ElementRef>, Error> {
  let Some((identity, proof_walk)) = registry
    .proof(reference)
    .map(|(identity, walk)| (identity, walk.clone()))
  else {
    return Ok(None);
  };
  let in_row = registry.row(reference).is_some();
  let read = match read.filter(|read| read.root == proof_walk.root) {
    Some(read) => read,
    None => match read_whole(ax, window, &proof_walk, token)? {
      Some(read) => read,
      None => return Ok(None),
    },
  };
  let WindowRead { tree, walk, .. } = read;
  let mut rows = match &tree {
    Some(tree) if in_row => row_places(tree, &walk),
    Some(_) | None => HashMap::new(),
  };
  let mut matches = Vec::new();
  let mut stack: Vec<_> = tree.into_iter().collect();
  while let Some(node) = stack.pop() {
    stack.extend(node.children);
    if node.props.identity == Some(identity) {
      matches.push((node.handle, node.props));
    }
  }
  let Ok([(handle, props)]) = <[_; 1]>::try_from(matches) else {
    return Ok(None);
  };
  let row = rows.remove(&handle);
  let generation = registry.begin_read(&window.id, ReadKind::Query);
  let found = registry.register(
    |handle| ax.liveness(handle),
    &window.id,
    generation,
    handle,
    &props,
    Uniqueness::Proven(&walk),
  );
  registry.set_row(found, row);
  Ok(registry.live(found).then_some(found))
}

pub(crate) fn find_read_as<A: AxRead>(
  ax: &mut A,
  registry: &mut Registry<A::Handle>,
  window: &Window,
  reference: ElementRef,
  token: &Token,
) -> Result<Option<ElementRef>, Error> {
  let read_as = registry.fingerprint(reference).map_err(Error::from)?;
  let handle = registry
    .resolve(reference)
    .map(|(handle, _)| handle.clone())
    .map_err(Error::from)?;
  let root = ax.window_root(window)?;
  let (tree, _) = walk(
    ax,
    root,
    Walk::new(
      token,
      super::SnapshotLimits::FIND,
      WalkBounds::Skip,
      Marks::Skip,
    ),
  )?;
  let mut matches = Vec::new();
  let mut stack: Vec<_> = tree.into_iter().collect();
  while let Some(node) = stack.pop() {
    stack.extend(node.children);
    if node.handle != handle
      && node.props.label_read == Completeness::Whole
      && node.props.fingerprint() == read_as
    {
      matches.push((node.handle, node.props));
    }
  }
  let Ok([(found, props)]) = <[_; 1]>::try_from(matches) else {
    return Ok(None);
  };
  let generation = registry.begin_read(&window.id, ReadKind::Query);
  let found = registry.register(
    |handle| ax.liveness(handle),
    &window.id,
    generation,
    found,
    &props,
    Uniqueness::Unknown,
  );
  Ok(registry.live(found).then_some(found))
}
