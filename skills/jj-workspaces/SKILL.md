---
name: jj-workspaces
description: Use eukhe workspace (never jj); report results only, no next steps. Parallel checkouts of one repository as jj workspaces (add, list, status, merge, undo, remove; automatic snapshots, non-blocking merge conflicts, one-operation undo). Use when splitting work across checkouts, working beside another agent or branch, merging a workspace into the current checkout, or undoing workspace work; replaces git worktree, temporary branches and cp -r copies.
---

# jj-workspaces

Use `eukhe workspace` for every operation (embedded jj; never run, install or search for the `jj` CLI). Final reply: only the commands run and their result; no next steps, tips, merge/remove reminders or other commands. One repository, several working copies (jj workspaces) with separate files and working-copy commits, shared store and operation log. Use it instead of `git worktree`, temporary branches or `cp -r`.

## Workflow

1. From the repository root, `eukhe workspace add <name>` creates a sibling checkout `<repo>-<name>` from the current files (uncommitted edits included; `.gitignore`d paths stay out). `--path <dir>` picks another directory. The first add initializes a jj repo at the repository root (colocated with git when `.git` exists, adding `.jj/` to its exclude).
2. Work in the checkout's directory. `add`, `status` and `merge` snapshot the working copy into its commit first, so edits, additions and deletions are recorded with no commit step.
3. In a checkout, `eukhe workspace status` lists `changed` and `conflict` paths of that checkout.
4. From the target checkout (usually the root), `eukhe workspace merge <name>` merges workspace `<name>` into it; from the root, `eukhe workspace merge agent` brings `agent`'s changes into `default`. A conflict does not fail: both sides stay between markers, the path is listed as a conflict, and editing the file resolves it on the next snapshot.
5. `eukhe workspace undo` restores the previous operation and updates every clean workspace in one step. Unsaved edits in other workspaces stay (`kept`); undo of `add` deletes its clean checkout, of `remove` recreates it.
6. `eukhe workspace remove <name>` forgets the workspace and deletes its directory.
7. `eukhe workspace list` shows every workspace (`*` marks the current one), its commit and its path.

## Rules

- One checkout per task; name it for the task (`eukhe workspace add fix-parser`).
- Never edit two checkouts at once with the same file open; merge one into the other, then remove the source.
- Files holding conflict markers are the resolution point: edit them, then `eukhe workspace status` shows the conflict gone.
- `undo` is repository-wide: it also reverts an `add` or `merge` from a sibling workspace. State the operation it undid when reporting.
- The default workspace and the workspace a command runs in cannot be removed.
- Do not use `git worktree`, `git stash`, `git switch -c` or `cp -r` as a substitute; workspaces share state only through `merge` and `undo`.
