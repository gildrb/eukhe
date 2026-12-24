---
name: jj-workspaces
description: Parallel checkouts of one repository as jj workspaces managed by `eukhe workspace` (add, list, status, merge, undo, remove), with automatic snapshots, non-blocking merge conflicts and one-operation undo. Use when splitting work across separate checkouts, working beside another agent or branch in the same repository, merging another checkout back, or undoing its work; replaces git worktree, temporary branches and cp -r copies.
---

# jj-workspaces

One repository, several working copies (jj workspaces), each with its own files and working-copy commit, sharing one object store and operation log. `eukhe workspace` runs the embedded jj library: the `jj` binary is not needed. Use it instead of `git worktree`, temporary branches or `cp -r`.

## Workflow

1. `eukhe workspace add <name>` creates a sibling checkout `<repo>-<name>` from the current files (uncommitted edits included; `.gitignore`d paths stay out). `--path <dir>` picks another directory. The first add initializes a jj repo at the repository root (colocated with git when `.git` exists, adding `.jj/` to its exclude file).
2. Work in the checkout's directory. `add`, `status` and `merge` snapshot the working copy into its commit first, so edits, additions and deletions are recorded with no commit step.
3. `eukhe workspace status` lists `changed` and `conflict` paths of the current checkout.
4. `eukhe workspace merge <name>` merges another workspace's state into the current one. A conflict does not fail: both sides stay in the file between conflict markers, the path is listed as a conflict, and editing the file resolves it on the next snapshot.
5. `eukhe workspace undo` restores the repository's previous operation and checks every workspace out at it in one step.
6. `eukhe workspace remove <name>` forgets the workspace and deletes its directory. Run it when the work is merged or abandoned; never leave checkouts behind.
7. `eukhe workspace list` shows every workspace (`*` marks the current one), its commit and its path.

## Rules

- One checkout per task; name it for the task (`eukhe workspace add fix-parser`).
- Never edit two checkouts at once with the same file open; merge one into the other, then remove the source.
- Files holding conflict markers are the resolution point: edit them, then `eukhe workspace status` shows the conflict gone.
- `undo` is repository-wide: it also reverts an `add` or `merge` from a sibling workspace. State the operation it undid when reporting.
- The default workspace and the workspace a command runs in cannot be removed.
- Do not run `git worktree`, `git stash`, `git switch -c` or copy directories as a substitute; the workspaces share state only through `merge` and `undo`.
