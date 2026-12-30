---
name: refine
description: "Save a requested reusable procedure or delegation role for this session."
---

# Refine

Use for a requested session skill or subagent spec. Fix the cause of failures in the project. Keep facts in memory.

1. `await refine.run("turn the release checklist into a skill")` schedules a second model to review transcript evidence and apply a focused update. The instruction is optional.
2. Changes stay in this session. Only the user's `/refine --global` can apply a refinement across sessions.
3. Keep working. At turn end refinement rebuilds the system prompt and resumes with a harness message listing edits.

## Rules

- `await refine.status()` shows `pending` (queued this turn) and `in_flight` (planning or applying).
- One request per turn; a second `run` only replaces the instructions.
- `{"scheduled": False, "reason": ...}`: it cannot start now (no active turn); do not retry in a loop. Refinement runs only in a top-level session; elsewhere the call fails with an error.

To search stored entries or create, update or delete one skill or subagent spec, use synchronous `rlm.harness` calls: [API reference](./references/api.md).
