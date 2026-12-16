---
name: agent-message
description: Send a direct text message to your parent or one of your own children (by name, id or parent/child path), broadcast to all your children, or message another live session as a peer by active session id, name or suffix. Use to reply to your parent, to ask a child that already holds the context, to steer a running child, or to message a peer session. Find family with agent-observe.list_agents and live peers with agent-observe.list_peers.
---

# Agent Message

## Steps

1. Pick a family recipient: `await agent_observe.list_agents()` lists you, your parent and your children; read each child's `note`. Ask the child whose note shows it already has the context.
2. Send to a child: `await agent_message.send("Which file defines the retry policy?", receiver_name="explorer")` (optionally `receiver_role="child"`). Your parent needs no name: `receiver_role="parent"`.
3. Ambiguous child name: the error lists the matching ids; resend with one id or the `parent/child` path.
4. Message a live peer: `await agent_message.send_peer("the build is green", target="reviewer")`. Find `target` with `await agent_observe.list_peers()`; use its active session id, session name or an unambiguous suffix.
5. Need an answer: say so in the message. Not every message needs a reply.
6. Read the receipt: `delivered` reached an idle agent; `queued` waits for the busy agent's current work. Do not wait on it; the reply arrives as a message.

## Rules

- A family message to an idle, inactive or completed agent wakes it for a follow-up turn in its own context.
- Do not delete a child right after `send`: the follow-up may still run.
- Family reach is your parent and your own children only. Siblings, grandchildren and other roots are refused (`No child of this agent matches "..."`); route through the parent or child that owns them, or use `send_peer` for another live session.
- Peer reach is another live session on the same daemon; self, stopped, headless and unknown targets are refused. The daemon authenticates the sender from your worker session.
- Your identity is set by the daemon; never add a sender field.
- Size, rate and queue limits refuse a message with the reason; shorten it or wait.

Signature, receipts and broadcast: [API reference](./references/api.md).
