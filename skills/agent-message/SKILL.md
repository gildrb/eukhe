---
name: agent-message
description: "Message a parent, child or live peer, or broadcast to your children."
---

# Agent Message

1. `await agent_observe.list_agents()`; ask the child whose `note` shows it has the context. `await agent_message.send("Which file defines the retry policy?", receiver_name="explorer")`; optional `receiver_role="child"`. For your parent, use `receiver_role="parent"` without a name. Ambiguous child: use a listed id or `parent/child` path.
2. Peer: `await agent_observe.list_peers()`, then `await agent_message.send_peer("the build is green", target="reviewer")`. Target by active session id, name or unambiguous suffix.
3. Say if you need an answer. `delivered` reached an idle agent; `queued` waits for current work. Do not wait; replies arrive as messages.

## Rules

- A family message to an idle, inactive or completed agent wakes it for a follow-up turn in its own context.
- Do not delete a child right after `send`: the follow-up may still run.
- Family reach is your parent and your own children only. Siblings, grandchildren and other roots are refused (`No child of this agent matches "..."`); route through the parent or child that owns them, or use `send_peer` for another live session.
- Peer reach is another live session on the same daemon; self, stopped, headless and unknown targets are refused. The daemon authenticates the sender from your worker session.
- Your identity is set by the daemon; never add a sender field.
- Size, rate and queue limits refuse a message with the reason; shorten it or wait.

Signature, receipts and broadcast: [API reference](./references/api.md).
