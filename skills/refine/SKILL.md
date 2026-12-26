---
name: refine
description: "Improve future sessions after repeated failures or recurring delegation."
---

# Refine

Use after the same failure twice, a reusable success, repeated delegation (subagent spec) or repeated procedure (skill). Not for one-off facts. Change the smallest entry; harness-memory sessions also support memories and prompt notes.

1. `await refine.run("turn the release checklist into a skill")` schedules a second model to review transcript evidence and apply a focused update. The instruction is optional.
2. `global_=True` writes to the global store (every session); the default is this session's store.
3. Keep working. At turn end refinement rebuilds the system prompt and resumes with a harness message listing edits.

## Rules

- `await refine.status()` shows `pending` (queued this turn) and `in_flight` (planning or applying).
- One request per turn; a second `run` only replaces the instructions.
- `{"scheduled": False, "reason": ...}`: it cannot start now (no active turn); do not retry in a loop. Refinement runs only in a top-level session; elsewhere the call fails with an error.

To search stored entries or create, update or delete one skill or subagent spec, use synchronous `rlm.harness` calls: [API reference](./references/api.md).
