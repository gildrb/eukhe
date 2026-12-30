import assert from "node:assert/strict";
import { mkdtemp, writeFile } from "node:fs/promises";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test, type TestContext } from "node:test";

import { Eukhe, NotLoggedIn, UnknownModel, type EukheEvent } from "../src/index.ts";

const BIN = process.env["EUKHE_E2E_BIN"];
const skip = BIN === undefined ? "EUKHE_E2E_BIN is not set" : false;

const DAEMON_PROTOCOL_VERSION = 7;

type Sandbox = { home: string; socket: string; env: Record<string, string> };

async function sandbox(t: TestContext, script: unknown): Promise<Sandbox> {
  const home = await mkdtemp(join(tmpdir(), "eukhe-sdk-e2e-"));
  const socket = join(home, "daemon.sock");
  const env: Record<string, string> = {
    HOME: home,
    EUKHE_CODING_AGENT_DIR: join(home, ".eukhe"),
    EUKHE_DAEMON_SOCKET: socket,
    EUKHE_INTERNAL_WORKER_SUPERVISOR_LOST_EXIT_MS: "15000",
  };
  if (script !== null) {
    await writeFile(join(home, "script.json"), JSON.stringify(script));
    env["EUKHE_FAUX_SCRIPT"] = join(home, "script.json");
  }
  t.after(() => shutdownDaemon(socket));
  return { home, socket, env };
}

async function shutdownDaemon(socket: string): Promise<void> {
  const stream = connect(process.platform === "linux" ? `\0${socket}` : socket);
  const { promise: connected, resolve: opened, reject: refused } = Promise.withResolvers<boolean>();
  stream.once("connect", () => opened(true));
  stream.once("error", (error: NodeJS.ErrnoException) =>
    error.code === "ENOENT" || error.code === "ECONNREFUSED" ? opened(false) : refused(error),
  );
  if (!(await connected)) return;
  const id = "sdk-e2e-shutdown";
  stream.write(
    `${JSON.stringify({ type: "command", id, protocol: { name: "eukhe.daemon", version: DAEMON_PROTOCOL_VERSION }, command: { type: "shutdown" } })}\n`,
  );
  for await (const line of createInterface({ input: stream })) {
    const frame: unknown = JSON.parse(line);
    if (typeof frame === "object" && frame !== null && "id" in frame && frame.id === id) {
      assert.ok("success" in frame && frame.success === true, `daemon shutdown refused: ${line}`);
      break;
    }
  }
  stream.destroy();
}

async function collect(events: AsyncIterable<EukheEvent>): Promise<EukheEvent[]> {
  const seen: EukheEvent[] = [];
  for await (const event of events) seen.push(event);
  return seen;
}

test("start, session, prompt with run report, cancel, close", { skip, timeout: 180_000 }, async (t) => {
  const box = await sandbox(t, {
    engine: "faux",
    tokensPerSecond: 2,
    responses: ["SDK-OK", "a slow answer that streams for a long while, one word after another, until cancelled"],
  });
  const eukhe = await Eukhe.start({ cwd: box.home, bin: BIN ?? "", env: box.env });
  try {
    assert.equal(eukhe.extensions.$, "Eukhe");
    const session = await eukhe.session();

    const first = await collect(session.prompt("Reply with exactly: SDK-OK"));
    const text = first.flatMap((event) => (event.$ === "Text" ? [event.text] : [])).join("");
    assert.equal(text, "SDK-OK");
    assert.deepEqual(first.at(-1), { $: "TurnEnd", stopReason: "end_turn" });
    const report = first.at(-2);
    assert.ok(report?.$ === "RunReport", `the turn ends with its run report: ${JSON.stringify(first)}`);
    assert.equal(report.report.stopReason, "end_turn");
    assert.equal(report.report.answer, "SDK-OK");
    assert.deepEqual(report.report.ran, []);

    const second: EukheEvent[] = [];
    for await (const event of session.prompt("Take your time.")) {
      second.push(event);
      if (event.$ === "Text" && second.filter((seen) => seen.$ === "Text").length === 1) await session.cancel();
    }
    assert.deepEqual(second.at(-1), { $: "TurnEnd", stopReason: "cancelled" });
    assert.ok(second.some((event) => event.$ === "RunReport" && event.report.stopReason === "cancelled"));

    const budget = await session.budget.get();
    assert.ok(budget === null || typeof budget.phase === "string");
    assert.deepEqual(await session.effects(), { ran: [], unknown: [] });
    const undone = await session.undo();
    assert.deepEqual([undone.restored, undone.notUndone], [[], []]);
    await assert.rejects(eukhe.session({ model: "no-such/model" }), (error: unknown) => {
      assert.ok(error instanceof UnknownModel, String(error));
      assert.ok(error.available.length > 0);
      return true;
    });
  } finally {
    await eukhe.close();
  }
});

test("resume attaches only the requested conversation and rejects another workspace", { skip, timeout: 120_000 }, async (t) => {
  const box = await sandbox(t, { engine: "faux", responses: [{ userText: true }, { userText: true }] });
  const options = { bin: BIN ?? "", env: box.env };
  const eukhe = await Eukhe.start({ ...options, cwd: box.home });
  try {
    const [a, b] = await Promise.all([eukhe.session(), eukhe.session()]);
    assert.notEqual(a.id, b.id);
    const turns = await Promise.all([collect(a.prompt("alpha")), collect(b.prompt("bravo"))]);
    for (const [i, events] of turns.entries()) {
      const answer = i === 0 ? "alpha" : "bravo";
      assert.equal(events.flatMap((e) => e.$ === "Text" ? [e.text] : []).join(""), answer);
      assert.deepEqual(events.flatMap((e) => e.$ === "RunReport" ? [e.report.answer] : []), [answer]);
    }
    await a.close();
    const elsewhere = await Eukhe.start({ ...options, cwd: await mkdtemp(join(box.home, "other-")) });
    try {
      await assert.rejects(elsewhere.resume(a.id), { $: "AgentFailed", method: "session/resume", code: -32602 });
    } finally {
      await elsewhere.close();
    }
    const resumed = await eukhe.resume(a.id);
    const events = await collect(resumed.prompt("charlie"));
    const text = events.flatMap((e) => e.$ === "Text" ? [e.text] : []).join("");
    assert.equal(text, "alpha\n\ncharlie");
    assert.deepEqual(events.flatMap((e) => e.$ === "RunReport" ? [e.report.answer] : []), [text]);
    assert.deepEqual(events.at(-1), { $: "TurnEnd", stopReason: "end_turn" });
  } finally {
    await eukhe.close();
  }
});

test("no provider login is NotLoggedIn naming the login command", { skip, timeout: 120_000 }, async (t) => {
  const box = await sandbox(t, null);
  const eukhe = await Eukhe.start({ cwd: box.home, bin: BIN ?? "", env: box.env });
  try {
    await assert.rejects(eukhe.session(), (error: unknown) => {
      assert.ok(error instanceof NotLoggedIn, String(error));
      assert.equal(error.login.slashCommand, "/login");
      return true;
    });
  } finally {
    await eukhe.close();
  }
});
