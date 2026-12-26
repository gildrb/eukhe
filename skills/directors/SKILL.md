---
name: directors
description: "Steer /auto with reminders or required calls; inspect completion verdicts."
---

# Directors

Only the user starts or stops `/auto`; directors never start, pause or end it. Continuations run toward completion and passing checks, bounded by budget and progress.

- `await directors.remind(text)`: stack a next step, constraint or check; it waits for and leads the next continuation.
- `await directors.force_tool(tool, tries=1)`: only when that tool is required. After `1 + tries` requests without it the run fails.

## Checks

- `await directors.acceptance()` shows the task's acceptance checks and their last verdicts. Only the task's owner sets them.
- Read them before you say the work is done: the harness judges the final state against every check, and a failed check comes back as your next input with its evidence. Fix the work; never argue with the verdict.

## Progress

Each continuation needs a concrete new result. After `directors.stallSteps` consecutive stalls, the harness asks once for a change; at twice that, the run ends, not done. Change method, use a read-only helper or re-plan.

Return shapes: [API reference](./references/api.md).
