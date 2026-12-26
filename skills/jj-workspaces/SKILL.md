---
name: jj-workspaces
description: "Use eukhe workspace, not jj, for parallel edits, merges, conflicts and undo. Report results only."
---

# jj-workspaces

Use `eukhe workspace` for every operation; never run, install or search for `jj`. Report only commands run and their results, not next steps. Each workspace has separate files and a working-copy commit; all share one object store and operation log.

1. From the repository root, `eukhe workspace add <name>` creates a sibling `<repo>-<name>` or `--path <dir>` from current files including uncommitted edits, excluding `.gitignore`d paths. First add initializes jj at the root; with `.git`, it colocates and excludes `.jj/`.
2. Work in that directory. `add`, `status` and `merge` first snapshot edits, additions and deletions; no commit step. `eukhe workspace status` lists `changed` and `conflict` paths. `eukhe workspace list` shows every name, commit and path (`*` = current).
3. `eukhe workspace merge <name>` merges the source into the current checkout. Conflicts do not fail the merge: edit the marked file containing both sides, then `status` snapshots the resolution. Never edit the same open file in two checkouts at once.
4. `eukhe workspace undo` restores the previous repository operation across all clean workspaces; unsaved edits stay (`kept`). Undo of `add` removes its clean checkout; undo of `remove` recreates it. Report which operation it undid.
5. From the root, `eukhe workspace remove <name>` forgets the workspace and deletes its directory. The default and current workspaces cannot be removed.

Do not substitute `git worktree`, `git stash`, `git switch -c` or `cp -r`. Workspaces share edits through `merge` and `undo` only.
