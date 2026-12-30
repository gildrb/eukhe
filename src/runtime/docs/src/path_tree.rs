use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
struct BuilderNode {
  files: Vec<FileLeaf>,
  file_names: HashSet<String>,
  subdirs: Vec<BuilderDirectory>,
  dir_index: HashMap<String, usize>,
}

impl BuilderNode {
  fn add_file(&mut self, name: &str, key: &str) {
    if !self.file_names.insert(name.to_owned()) {
      return;
    }
    self.files.push(FileLeaf {
      name: name.to_owned(),
      key: key.to_owned(),
    });
  }

  fn child_mut(&mut self, name: &str) -> &mut Self {
    let index = if let Some(index) = self.dir_index.get(name) {
      *index
    } else {
      let index = self.subdirs.len();
      self.dir_index.insert(name.to_owned(), index);
      self.subdirs.push(BuilderDirectory {
        name: name.to_owned(),
        node: Self::default(),
      });
      index
    };
    &mut self.subdirs[index].node
  }
}

#[derive(Debug)]
struct BuilderDirectory {
  name: String,
  node: BuilderNode,
}

#[derive(Debug)]
struct FileLeaf {
  name: String,
  key: String,
}

#[derive(Debug)]
struct Directory {
  name: String,
  node: PathTreeNode,
}

#[derive(Debug)]
struct PathTreeNode {
  files: Vec<FileLeaf>,
  subdirs: Vec<Directory>,
}

#[derive(Debug)]
pub(crate) struct PathTree {
  root: PathTreeNode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GroupedTreeEventKind {
  Directory,
  File,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GroupedTreeEvent<'a> {
  pub(crate) kind: GroupedTreeEventKind,
  pub(crate) depth: usize,
  pub(crate) name: &'a str,
  pub(crate) key: &'a str,
}

impl GroupedTreeEvent<'_> {
  pub(crate) const fn starts_group(self) -> bool {
    matches!(self.kind, GroupedTreeEventKind::Directory) || self.depth == 0
  }

  pub(crate) const fn heading_level(self) -> usize {
    self.depth + 1
  }
}

pub(crate) fn build_path_tree<'a>(entries: impl IntoIterator<Item = (&'a str, bool)>) -> PathTree {
  let mut root = BuilderNode::default();
  for (path, is_dir) in entries {
    let normalized = path.replace('\\', "/");
    let trimmed = normalized.strip_suffix('/').unwrap_or(&normalized);
    if trimmed.is_empty() {
      continue;
    }
    let mut node = &mut root;
    let mut segments = trimmed.split('/').peekable();
    while let Some(segment) = segments.next() {
      if !is_dir && segments.peek().is_none() {
        node.add_file(segment, path);
        break;
      }
      node = node.child_mut(segment);
    }
  }
  PathTree {
    root: finish_node(root),
  }
}

fn finish_node(node: BuilderNode) -> PathTreeNode {
  PathTreeNode {
    files: node.files,
    subdirs: node.subdirs.into_iter().map(finish_directory).collect(),
  }
}

fn finish_directory(mut directory: BuilderDirectory) -> Directory {
  while directory.node.files.is_empty() && directory.node.subdirs.len() == 1 {
    let Some(only) = directory.node.subdirs.pop() else {
      break;
    };
    directory.name.push('/');
    directory.name.push_str(&only.name);
    directory.node = only.node;
  }
  Directory {
    name: directory.name,
    node: finish_node(directory.node),
  }
}

#[derive(Debug)]
struct WalkFrame<'a> {
  node: &'a PathTreeNode,
  depth: usize,
  next_file: usize,
  next_dir: usize,
}

#[derive(Debug)]
pub(crate) struct PathTreeIter<'a> {
  stack: Vec<WalkFrame<'a>>,
}

impl<'a> Iterator for PathTreeIter<'a> {
  type Item = GroupedTreeEvent<'a>;

  fn next(&mut self) -> Option<Self::Item> {
    loop {
      let frame = self.stack.last_mut()?;
      if let Some(file) = frame.node.files.get(frame.next_file) {
        frame.next_file += 1;
        return Some(GroupedTreeEvent {
          kind: GroupedTreeEventKind::File,
          depth: frame.depth,
          name: &file.name,
          key: &file.key,
        });
      }
      if let Some(directory) = frame.node.subdirs.get(frame.next_dir) {
        frame.next_dir += 1;
        let depth = frame.depth;
        self.stack.push(WalkFrame {
          node: &directory.node,
          depth: depth + 1,
          next_file: 0,
          next_dir: 0,
        });
        return Some(GroupedTreeEvent {
          kind: GroupedTreeEventKind::Directory,
          depth,
          name: &directory.name,
          key: "",
        });
      }
      self.stack.pop();
    }
  }
}

pub(crate) fn walk_path_tree(tree: &PathTree) -> PathTreeIter<'_> {
  PathTreeIter {
    stack: vec![WalkFrame {
      node: &tree.root,
      depth: 0,
      next_file: 0,
      next_dir: 0,
    }],
  }
}

pub(crate) fn format_grouped_paths(paths: &[&str]) -> String {
  let tree = build_path_tree(paths.iter().map(|path| (*path, path.ends_with('/'))));
  let mut output = String::new();
  for event in walk_path_tree(&tree) {
    if !output.is_empty() {
      output.push('\n');
    }
    match event.kind {
      GroupedTreeEventKind::Directory => {
        output.push_str(&"#".repeat(event.heading_level()));
        output.push(' ');
        output.push_str(event.name);
        output.push('/');
      }
      GroupedTreeEventKind::File => output.push_str(event.name),
    }
  }
  output
}

#[cfg(test)]
#[path = "path_tree_tests.rs"]
mod tests;
