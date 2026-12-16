---
name: agent-observe
description: Read-only view of your kin - yourself, your parent and your own children - with each one's status and a one-line note of its latest work, plus other live sessions on the daemon (peers); read one agent's detail or preview its recent messages. Use before you message or spawn, to find the child that already holds the context, to check what a child is doing, or to find a live peer to message. It never changes another session.
---

# Agent Observe

## Steps

1. Family roster: `roster = await agent_observe.list_agents()`. Rows are you, your parent and your children; each has `relationship` (`parent`/`child`), `sessionName`, `status` and a `note` (its latest report or progress note, else its task).
2. Route: a note that matches your question means that child has the context. Ask it with `agent_message.send(..., receiver_name=...)` before you redo its work or spawn a new child.
3. Detail, only when the note is not enough: `await agent_observe.get_agent(target)`, then `await agent_observe.recent_messages(target, limit=8)`.
4. Peers: `peers = await agent_observe.list_peers()` lists other live sessions on the same daemon with `activeSessionId`, optional `sessionName` and `firstMessage`, `cwd`, `status`, model and activity counts. Message one with `await agent_message.send_peer(..., target=peer["activeSessionId"])`.

## Rules

- Read-only: it cannot prompt, steer, rename or stop a session. To act, message (agent-message) or use the subagent handles (subagents).
- Prefer notes and status to transcripts: previews cost context.
- Family reach is your parent and your own children only; siblings and other relatives are refused.
- Peer reach is other live sessions on the same daemon; your own session and headless sessions are excluded, and a headless caller receives an empty peer list.

Fields and limits: [API reference](./references/api.md).
