---
name: subagents
description: "Before rlm.split or rlm.spawn, choose writers, readers or tool-free rlm.query."
---

# Subagents

Default: work alone. Use `rlm.query(prompt, context)` for a tool-free function over data. Use `rlm.spawn(task)` for read-only search, long logs or review when a compact result suffices; not one known lookup or command.

1. `rlm.split(left, right)` creates exactly two children. Both halves must merit separate planning (several edits or files), write disjoint scopes and not need each other's result. Read-only helpers are extra leaves.
2. Name each half's files or directories: `left={"scope": ["crates/a"], "task": "..."}`. You retain the rest (`own`), including shared lockfiles, `mod.rs`, indexes and generated code. A child needing those reports a conflict.
3. Children never see this conversation. Supply goal, paths, facts, constraints and acceptance check. Pass work ids in `items`; children account for each and return `stopped` with unfinished items.
4. Each child checks its own copy of your current workspace (uncommitted edits included) and reports. Meanwhile work your scope. Children may split within theirs: max depth 3, 15 agents.

## Integrate

- A checked child needs a passing verdict before automatic handback. Only scoped writes apply. Out-of-scope writes stay under `conflicts/`; resolve them in your own scope.
- Results arrive as agent messages. When only their results remain, `await jobs.wait()`; a user message ends the wait first. Never poll; never end the turn while children run.
- Verify the real caller with inputs the writer did not choose. Keep only algorithmic logic, boundary I/O and integration tests. Delete the rest in scope. If a canned answer could pass, the check is insufficient.
- A failed child runs once more on its own; a second failure reaches you with its partial work. Absorb it (do that scope yourself) or leave it.

## Refusals

A refused split states its rule (scopes overlap or leave a gap, a half is empty, depth or node bound, budget). Act on it: fix the scopes, do the work here, or wait. Never retry unchanged.

Signatures and types: [API reference](./references/api.md).
