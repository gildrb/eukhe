import { expect, test } from "vite-plus/test";
import { liveRate, openSession, reduce } from "./turn.ts";
import type { Message, SessionEvent } from "./types.ts";

const reply = (text: string): Message => ({ role: "assistant", content: [{ type: "text", text }] });

const delta = (text: string, change: string, outputTokens?: number): SessionEvent => ({
  type: "message_update",
  message: reply(text),
  assistantMessageEvent: { type: "text_delta", delta: change },
  ...(outputTokens === undefined ? {} : { outputTokens }),
});

test("reopening a session keeps a user's own bracketed Signal text in the title", () => {
  const content = "[Signal reply rules: minhas] índigo";
  const session = openSession(
    {
      session: { id: "s", path: "/s" },
      state: null,
      summary: null,
      messages: [{ role: "user", content }],
      cursor: null,
      replay: null,
    },
    null,
    0,
  );
  expect(session.title).toBe(content);
});

test("a live prompt keeps its complete Unicode first line until the daemon names it", () => {
  const first = `${"x".repeat(79)}\u{1D11E}e\u0301 завершено`;
  const session = openSession(
    {
      session: { id: "s", path: "/s" },
      state: null,
      summary: null,
      messages: [],
      cursor: null,
      replay: null,
    },
    null,
    0,
  );
  const message: Message = { role: "user", content: `${first}\r\nDetails` };
  const live = reduce(session, { type: "message_end", message }, 1);
  expect(live.title).toBe(first);
  expect(reduce(live, { type: "session_info_changed", name: "Score" }, 2).title).toBe("Score");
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
    [400, delta("Hello, wor", "lo, wor")],
    [600, delta("Hello, world and more", "ld and more", 6)],
  ];
  const rates = events.map(([now, event]) => {
    session = reduce(session, event, now);
    return liveRate(session.turn);
  });
  expect(rates).toEqual([null, null, null, null, 12]);
});
