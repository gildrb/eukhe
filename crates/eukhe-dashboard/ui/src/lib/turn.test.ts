// The live writing rate reads the daemon's count of the open reply's output
// tokens (`message_update.outputTokens`), never its character count.

import { expect, test } from "vite-plus/test";
import { assistantMessage, assistantText, liveRate, openSession, reduce } from "./turn.ts";
import type { Message, SessionEvent } from "./types.ts";

const reply = (text: string): Message => ({ role: "assistant", content: [{ type: "text", text }] });

const delta = (text: string, change: string, outputTokens?: number): SessionEvent => ({
  type: "message_update",
  message: reply(text),
  assistantMessageEvent: { type: "text_delta", delta: change },
  ...(outputTokens === undefined ? {} : { outputTokens }),
});

test("the live rate is the last count over the time from the first delta to it", () => {
  let session = openSession(
    {
      session: { id: "s", path: "/s" },
      state: null,
      summary: null,
      messages: null,
      cursor: null,
      replay: null,
    },
    null,
    0,
  );
  const events: [number, SessionEvent][] = [
    [0, { type: "agent_start" }],
    [10, { type: "message_start", message: reply(""), assistantMessageEvent: { type: "start" } }],
    [100, delta("Hel", "Hel", 1)],
    // An uncounted frame keeps the last count and its time.
    [400, delta("Hello, wor", "lo, wor")],
    [600, delta("Hello, world and more", "ld and more", 6)],
  ];
  const rates = events.map(([now, event]) => {
    session = reduce(session, event, now);
    return liveRate(session.turn);
  });
  // 6 tokens over the 500 ms from the first delta to their count.
  expect(rates).toEqual([null, null, null, null, 12]);
});

test("the assistant lookup takes the newest assistant message and skips the rest", () => {
  const user: Message = { role: "user", content: "hi" };
  const first: Message = { role: "assistant", content: "one" };
  const last: Message = { role: "assistant", content: "two", usage: { input: 1, output: 2 } };
  const messages = [user, first, user, last];
  expect(assistantMessage(messages)).toBe(last);
  expect(assistantMessage([user, user])).toBeUndefined();
  expect(assistantMessage([])).toBeUndefined();
  expect(assistantText(messages)).toBe("one\n\ntwo");
  expect(assistantText([user, { role: "assistant", content: "" }, user])).toBe("");
});
