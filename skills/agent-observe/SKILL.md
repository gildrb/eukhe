---
name: agent-observe
description: "Find informed agents before messaging or spawning; inspect status and messages."
---

# Agent Observe

1. `roster = await agent_observe.list_agents()`: you, your parent and your children. Read `relationship`, `sessionName`, `status`, `note` (latest report or progress, else task).
2. Matching note: ask that child with `agent_message.send(..., receiver_name=...)` before repeating work or spawning. Only if the note is insufficient: `await agent_observe.get_agent(target)`, then `await agent_observe.recent_messages(target, limit=8)`.
3. `peers = await agent_observe.list_peers()`: live peers' ids, names, first message, cwd, status, model and activity. Use `await agent_message.send_peer(..., target=peer["activeSessionId"])`; see the reference for optional fields.

## Rules

- Read-only: it cannot prompt, steer, rename or stop a session. To act, message (agent-message) or use the subagent handles (subagents).
- Family reach is your parent and your own children only; siblings and other relatives are refused.
- Peer reach is other live sessions on the same daemon; your own session and headless sessions are excluded, and a headless caller receives an empty peer list.

Fields and limits: [API reference](./references/api.md).
