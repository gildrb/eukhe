---
name: rlm-heartbeat
description: "Manage recurring agent wake-ups to check progress; not the user's /heartbeat."
---

# RLM Heartbeat

1. `await rlm_heartbeat.list()` first; update instead of duplicating. Write an instruction a cold turn can execute: what to inspect, completion condition, action on completion.
2. `await rlm_heartbeat.create(instruction, interval="10m", label="tests")` re-prompts this session on schedule. Default interval: 5 minutes. Label concurrent heartbeats.
3. `"steer"` (default) interrupts busy turns; prefer `"follow_up"` (waits for turn end) unless urgent.
4. At completion `await rlm_heartbeat.delete(id)`, or pause with `update(id, status="pause")`.

## Rules

- Only for agent-internal recurring checks. A request about `/heartbeat` is the user's own surface: tell the user to use `/heartbeat`.
- Do not use a heartbeat to wait for a child or a `bash()` command: their ends already arrive as messages.

Signatures: [API reference](./references/api.md).
