---
name: factory
description: "Run, watch, pause or resume a saved agent machine or reusable workflow."
---

# Factory

Factories run validated machines to quiescence in the background. Each state uses a subagent spec; guarded transitions feed captured outputs to later prompts. Use factories for saved fan-outs, bounded review/fix loops, joins and one child per list item. For one-off fan-out or pipelines use `workflow`; for a few independent children use `subagents`.

A state without `scope` is read-only; a writing state names its files (`"scope": ["docs/{topic}.md"]`), and its instances start together as one batch of the agent tree.

1. First `print(rlm.factory.help())`: states, ports, guards, joins, foreach, residents, budgets and calls, even when disabled (the default).
2. Reuse an existing machine: `eukhe factory list` includes bundled and user machines.
3. Store with `rlm.harness.create_factory(...)`: exactly one of machine form or `dag` sugar. Invalid specs are refused, never stored; fix the reported error and retry.
4. `await rlm.factory.run("<spec_id>")` returns a run id immediately. Work independently, then `rlm.factory.watch(run_id, timeout)` or `rlm.factory.status(run_id)`.
5. A pause (`escalate` after failure, or run budget) waits for you, not the user. Read status; `resume`, change the spec and rerun, or `stop`. Report the outcome.

## Refusals

- `the factory is disabled; run /factory on to enable it`: `/factory on` is the user's setting. Do the same work with the `workflow` tool or the subagents skill, and name `/factory on` in your final answer.
- `/factory off` is refused while runs are live, so a running factory keeps its stop path.

Library, TUI page and settings: [references/guide.md](references/guide.md).
