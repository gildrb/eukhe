---
name: compact
description: "Check context usage or compact old history when more work remains."
---

# Compact

At high usage, compact at a finished step, not mid-thought. Never shorten answers or end a turn to compact.

1. Unsure? `await compact.status()` gives `tokens`, `context_window`, `percent` (`None` after compaction until the next response) and `scheduled`.
2. `await compact.run("keep the failing test names and the migration checklist")`. Instructions are optional. Result: `{"scheduled": True}`, or `{"scheduled": False, "reason": ...}` if nothing to compact.
3. Keep working. One request per turn; another `run` replaces its instructions. At turn end the harness resumes you with the summary and recent messages. REPL variables, imports and helpers survive.
