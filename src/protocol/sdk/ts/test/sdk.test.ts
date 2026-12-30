import assert from "node:assert/strict";
import { access, chmod, mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { Acceptance, RunReportNotification } from "../src/extensions.ts";
import {
  Eukhe,
  EukheError,
  MINIMUM_EUKHE_VERSION,
  NotInstalled,
  NotLoggedIn,
  TooOld,
  Unsupported,
  UnknownModel,
  type EukheEvent,
} from "../src/index.ts";

test("reports and acceptance reads retain the observed output and the state it belongs to", () => {
  const observation = {
    at: 4, attackedAt: 12, path: "sum.py", witness: "sum(-1,2)", required: "1",
    outcome: "fails", got: "3", note: "original failed",
  };
  const mutant = { ...observation, outcome: "survived", got: "0", note: "replacement passed" };
  const stale = { ...observation, at: 3, attackedAt: 10 };
  const common = { state: 4, revision: 7, label: "failed", checks: [] };
  const acceptance = Acceptance.parse({
    acceptance: { ...common, attacks: [stale, mutant, observation], claimed: false, tries: 2, maxReturns: 2 },
  });
  const report = RunReportNotification.parse({
    ...common, sessionId: "session", promptTurnId: 1, stopReason: "end_turn", answer: "sum(-1,2) returned 3 instead of 1",
    certified: false, attacks: [mutant, observation], ran: [], unknown: [], left: [],
  });
  assert.deepEqual(acceptance.attacks, [stale, mutant, observation]);
  assert.equal(acceptance.label, "failed");
  assert.equal(report.label, acceptance.label);
  assert.equal(report.state, acceptance.state);
  assert.equal(report.revision, acceptance.revision);
  assert.deepEqual(report.attacks, acceptance.attacks?.filter((mark) => mark.at === acceptance.state));
});

test("acceptance checks retain typed verdict, evidence, state and strength details, and accept legacy checks", () => {
  const base = {
    label: "checks_passed_not_certified",
    state: 4,
    revision: 7,
    claimed: true,
    tries: 1,
    maxReturns: 2,
  };
  const acceptance = Acceptance.parse({
    acceptance: {
      ...base,
      checks: [
        {
          spec: { kind: "command", command: "npm test" },
          result: { verdict: "confirmed", at: 4, summary: "passed", evidence: "exit 0", judgedAt: 5, extra: "kept" },
          strength: {
            caught: 8,
            ran: 10,
            planned: 10,
            at: 4,
            survivors: [{ path: "src/a.ts", line: 12, change: "x !== y", extra: "kept" }],
            note: "two survived",
            measuredAt: 6,
            extra: "kept",
          },
          extra: "kept",
        },
        { spec: { kind: "intent" }, extra: "kept" },
        { spec: { kind: "judge", condition: "good" }, strength: { caught: 1, ran: 1, planned: 1, at: 4, measuredAt: 5 } },
      ],
    },
  });
  const [evidenced, legacy, measured] = acceptance.checks;
  assert.ok(evidenced);
  assert.ok(legacy);
  assert.ok(measured);
  assert.equal(evidenced.result?.verdict, "confirmed");
  assert.equal(evidenced.result?.evidence, "exit 0");
  assert.equal(evidenced.result?.at, 4);
  assert.equal(evidenced.result?.judgedAt, 5);
  assert.equal(evidenced.result?.["extra"], "kept");
  assert.equal(evidenced.strength?.measuredAt, 6);
  assert.equal(evidenced.strength?.caught, 8);
  assert.equal(evidenced.strength?.["extra"], "kept");
  assert.deepEqual(evidenced.strength?.survivors, [
    { path: "src/a.ts", line: 12, change: "x !== y", extra: "kept" },
  ]);
  assert.equal(evidenced["extra"], "kept");
  assert.equal(legacy.result, undefined);
  assert.equal(legacy.strength, undefined);
  assert.equal(legacy["extra"], "kept");
  assert.equal(measured.strength?.survivors, undefined);
  assert.equal(measured.strength?.note, undefined);

  const accepts = (check: unknown): boolean => Acceptance.safeParse({ acceptance: { ...base, checks: [check] } }).success;
  assert.equal(
    accepts({ spec: { kind: "intent" }, result: { verdict: "confirmed", at: 1, summary: "", evidence: "", judgedAt: 1 } }),
    true,
  );
  assert.equal(
    accepts({ spec: { kind: "intent" }, result: { verdict: "maybe", at: 1, summary: "", evidence: "", judgedAt: 1 } }),
    false,
  );
  assert.equal(
    accepts({ spec: { kind: "intent" }, result: { verdict: "confirmed", at: 1, summary: "", evidence: 1, judgedAt: 1 } }),
    false,
  );
  assert.equal(
    accepts({ spec: { kind: "intent" }, result: { verdict: "confirmed", at: 1, summary: "", judgedAt: 1 } }),
    false,
  );
  assert.equal(accepts({ spec: { kind: "intent" }, result: "confirmed" }), false);
  assert.equal(
    accepts({
      spec: { kind: "intent" },
      strength: { caught: 1, ran: 1, planned: 1, at: 1, survivors: [{ path: "a", line: "1", change: "x" }], measuredAt: 1 },
    }),
    false,
  );
  assert.equal(
    accepts({ spec: { kind: "intent" }, strength: { caught: 1, ran: 1, planned: 1, at: 1, survivors: "none", measuredAt: 1 } }),
    false,
  );
  assert.equal(accepts({ spec: { kind: "intent" }, strength: { caught: 1, ran: 1, planned: 1, at: 1 } }), false);

  const report = {
    sessionId: "session",
    promptTurnId: 1,
    stopReason: "end_turn",
    answer: "done",
    label: "checks_passed_not_certified",
    certified: false,
    ran: [],
    unknown: [],
    left: [],
  };
  const reportCheck = (verdict: string) => [{ kind: "intent", text: "done", verdict, summary: null }];
  assert.equal(RunReportNotification.safeParse({ ...report, checks: reportCheck("confirmed") }).success, true);
  assert.equal(RunReportNotification.safeParse({ ...report, checks: reportCheck("maybe") }).success, false);
});

const STUB = fileURLToPath(new URL("./fixtures/stub-agent.ts", import.meta.url));

async function stub(mode: "plain" | "eukhe" | "logged-out", version: string = MINIMUM_EUKHE_VERSION): Promise<Eukhe> {
  const cwd = await mkdtemp(join(tmpdir(), "eukhe-sdk-"));
  return Eukhe.start({ cwd, bin: STUB, env: { STUB_MODE: mode, STUB_VERSION: version } });
}

async function collect(events: AsyncIterable<EukheEvent>): Promise<EukheEvent[]> {
  const seen: EukheEvent[] = [];
  for await (const event of events) seen.push(event);
  return seen;
}

test("a missing binary is NotInstalled, naming the install command", async () => {
  const missing = join(tmpdir(), "no-such-dir", "eukhe");
  await assert.rejects(Eukhe.start({ cwd: tmpdir(), bin: missing }), (error: unknown) => {
    assert.ok(error instanceof NotInstalled);
    assert.equal(error.$, "NotInstalled");
    assert.deepEqual(error.searched, [missing]);
    assert.equal(error.installCommand, "npx eukhe install");
    return true;
  });
});

test("a release older than the minimum is TooOld and never receives acp", async () => {
  const dir = await mkdtemp(join(tmpdir(), "eukhe-old-"));
  const old = join(dir, "eukhe");
  const ran = join(dir, "ran");
  await writeFile(old, `#!/bin/sh\nif [ "$1" = --version ]; then echo 0.10.80; exit 0; fi\necho "$@" > '${ran}'\n`);
  await chmod(old, 0o755);
  await assert.rejects(Eukhe.start({ cwd: dir, bin: old }), (error: unknown) => {
    assert.ok(error instanceof TooOld);
    assert.equal(error.found, "0.10.80");
    assert.equal(error.minimum, MINIMUM_EUKHE_VERSION);
    assert.equal(error.updateCommand, "eukhe update");
    return true;
  });
  await assert.rejects(access(ran), { code: "ENOENT" });
});

test("a newer release and a source build (X.Y.Z-dev) start", async () => {
  for (const version of ["0.11.0", "1.0.0", "0.10.0-dev"]) {
    const eukhe = await stub("plain", version);
    await eukhe.close();
  }
});

test("instanceof EukheError narrows to the failure union", async () => {
  try {
    await stub("plain", "0.9.99");
    assert.fail("started an old release");
  } catch (error) {
    if (!(error instanceof EukheError)) throw error;
    switch (error.$) {
      case "TooOld":
        assert.equal(error.found, "0.9.99");
        break;
      case "NotInstalled":
      case "NotLoggedIn":
      case "Unsupported":
      case "UnknownModel":
      case "TurnInProgress":
      case "AgentFailed":
      case "AgentExited":
        assert.fail(error.message);
      default: {
        const _: never = error;
        return _;
      }
    }
  }
});

test("an empty PATH and install dir is NotInstalled", async () => {
  const empty = await mkdtemp(join(tmpdir(), "eukhe-empty-"));
  const saved = { path: process.env["PATH"], bin: process.env["EUKHE_BIN"], dir: process.env["EUKHE_INSTALL_BIN_DIR"] };
  process.env["PATH"] = empty;
  delete process.env["EUKHE_BIN"];
  process.env["EUKHE_INSTALL_BIN_DIR"] = empty;
  try {
    await assert.rejects(Eukhe.start({ cwd: tmpdir() }), NotInstalled);
  } finally {
    process.env["PATH"] = saved.path;
    if (saved.bin !== undefined) process.env["EUKHE_BIN"] = saved.bin;
    if (saved.dir === undefined) delete process.env["EUKHE_INSTALL_BIN_DIR"];
    else process.env["EUKHE_INSTALL_BIN_DIR"] = saved.dir;
  }
});

test("a plain ACP agent streams typed events and refuses eukhe extensions as Unsupported", async () => {
  const eukhe = await stub("plain");
  try {
    assert.deepEqual(eukhe.extensions, { $: "PlainAcp" });
    const session = await eukhe.session();
    const events = await collect(session.prompt("hi"));
    assert.deepEqual(events, [
      { $: "Thinking", text: "thinking" },
      { $: "Plan", entries: [{ content: "answer", priority: "high", status: "in_progress" }] },
      { $: "ToolCallStart", id: "t1", title: "python", kind: "execute", input: { code: "1+1" } },
      { $: "ToolCallUpdate", id: "t1", title: null, content: null, output: undefined },
      { $: "ToolCallEnd", id: "t1", outcome: "completed", content: null, output: "2" },
      { $: "Text", text: 'model=["faux","faux-1"]' },
      { $: "TurnEnd", stopReason: "end_turn" },
    ]);
    for (const call of [() => session.budget.get(), () => session.undo(), () => session.diff(), () => session.effects()]) {
      await assert.rejects(call(), (error: unknown) => error instanceof Unsupported);
    }
    await assert.rejects(session.acceptance.get(), (error: unknown) => {
      assert.ok(error instanceof Unsupported);
      assert.equal(error.feature, "acceptance");
      return true;
    });
  } finally {
    await eukhe.close();
  }
});

test("session({model}) picks the model by provider/id and refuses an unknown one", async () => {
  const eukhe = await stub("plain");
  try {
    const session = await eukhe.session({ model: "faux/faux-2" });
    const text = (await collect(session.prompt("hi"))).flatMap((event) => (event.$ === "Text" ? [event.text] : []));
    assert.deepEqual(text, ['model=["faux","faux-2"]']);
    await assert.rejects(eukhe.session({ model: "faux/nope" }), (error: unknown) => {
      assert.ok(error instanceof UnknownModel);
      assert.deepEqual(error.available, ["faux/faux-1", "faux/faux-2"]);
      return true;
    });
  } finally {
    await eukhe.close();
  }
});

test("cancel ends the turn with TurnEnd cancelled, after its run report", async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    const seen: EukheEvent[] = [];
    for await (const event of session.prompt("wait")) {
      seen.push(event);
      if (event.$ === "Text") await session.cancel();
    }
    assert.deepEqual(
      seen.slice(-2).map((event) => event.$),
      ["RunReport", "TurnEnd"],
    );
    assert.deepEqual(seen.at(-1), { $: "TurnEnd", stopReason: "cancelled" });
    const report = seen.at(-2);
    assert.ok(report?.$ === "RunReport");
    assert.equal(report.report.stopReason, "cancelled");
    assert.equal(report.report.answer, "done");
  } finally {
    await eukhe.close();
  }
});

test("leaving the loop early cancels the turn and frees the session", async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    for await (const event of session.prompt("wait")) {
      if (event.$ === "Text") break;
    }
    const again = await collect(session.prompt("hi"));
    assert.deepEqual(again.at(-1), { $: "TurnEnd", stopReason: "end_turn" });
  } finally {
    await eukhe.close();
  }
});

test("return interrupts a pending read even before the first update", { timeout: 10_000 }, async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    const turn = session.prompt("silent");
    const pending = turn.next();
    await assert.rejects(collect(session.prompt("overlap")), { $: "TurnInProgress" });
    const [read, ended] = await Promise.all([pending, turn.return(undefined)]);
    assert.equal(read.done, true);
    assert.equal(ended.done, true);
    const next = await collect(session.prompt("report-only"));
    assert.deepEqual(next.at(-1), { $: "TurnEnd", stopReason: "end_turn" });
  } finally {
    await eukhe.close();
  }
});

test("a cancelled stream can drain after the next turn without cancelling it", { timeout: 10_000 }, async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    const old = session.prompt("wait");
    await old.next();
    await Promise.all([session.cancel(), session.cancel()]);
    const current = session.prompt("wait");
    await current.next();
    const rest = await collect(old);
    assert.deepEqual(rest.at(-1), { $: "TurnEnd", stopReason: "cancelled" });
    await assert.rejects(collect(session.prompt("overlap")), { $: "TurnInProgress" });
    await current.return(undefined);
  } finally {
    await eukhe.close();
  }
});

test("only current updates and the current report reach parallel and resumed sessions", async () => {
  const eukhe = await Eukhe.start({
    cwd: ".", bin: STUB, env: { STUB_MODE: "eukhe", STUB_VERSION: MINIMUM_EUKHE_VERSION },
  });
  try {
    const [a, b] = await Promise.all([eukhe.session(), eukhe.session({ model: "faux/faux-2" })]);
    await collect(a.prompt("first"));
    const streams = await Promise.all([collect(a.prompt("mixed")), collect(b.prompt("mixed"))]);
    assert.deepEqual(streams.map((events) => events.map((event) => {
      if (event.$ === "RunReport") return [event.report.promptTurnId, event.report.answer];
      return event;
    })), [
      [{ $: "Text", text: 'model=["faux","faux-1"]' }, [2, 'model=["faux","faux-1"]'], { $: "TurnEnd", stopReason: "end_turn" }],
      [{ $: "Text", text: 'model=["faux","faux-2"]' }, [1, 'model=["faux","faux-2"]'], { $: "TurnEnd", stopReason: "end_turn" }],
    ]);
    await assert.rejects(eukhe.resume(a.id), { $: "AgentFailed", method: "session/resume" });
    await a.close();
    await assert.rejects(eukhe.resume("missing"), { $: "AgentFailed", method: "session/resume", code: -32002 });
    const resumed = await eukhe.resume(a.id, { model: "faux/faux-2" });
    assert.equal(resumed.id, a.id);
    const events = await collect(resumed.prompt("mixed"));
    assert.deepEqual(events, streams[1]);
  } finally {
    await eukhe.close();
  }
});

test("a failed request preserves its report and error; a report-only answer becomes visible once", { timeout: 10_000 }, async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    await assert.rejects(collect(session.prompt("rejected")), { $: "AgentFailed", method: "session/prompt", code: -32602 });
    const failed: EukheEvent[] = [];
    await assert.rejects(async () => {
      for await (const event of session.prompt("failed")) failed.push(event);
    }, { $: "AgentFailed", method: "session/prompt", code: -32603, data: { details: "offline" } });
    assert.deepEqual(failed.map((event) => event.$), ["Thinking", "RunReport"]);
    const report = failed.at(-1);
    assert.ok(report?.$ === "RunReport");
    assert.equal(report.report.error, "provider failed");
    assert.equal(report.report.stopReason, null);
    for (const prompt of ["inconsistent", "missing", "malformed-while-running"]) {
      await assert.rejects(collect(session.prompt(prompt)), { $: "AgentFailed", method: "_eukhe/run_report" });
    }
    const ok = await collect(session.prompt("report-only"));
    assert.deepEqual(ok.map((event) => event.$), ["Thinking", "Text", "RunReport", "TurnEnd"]);
    assert.deepEqual(ok[1], { $: "Text", text: "done" });
  } finally {
    await eukhe.close();
  }
});

test("closing the client also owns agents still launching and prevents new launches", { timeout: 10_000 }, async () => {
  const eukhe = await stub("eukhe");
  await eukhe.session();
  const opening = assert.rejects(eukhe.session(), (error: unknown) => error instanceof EukheError);
  await Promise.all([opening, eukhe.close(), eukhe.close()]);
  await assert.rejects(eukhe.session(), { $: "AgentFailed", method: "session/new" });
});

test("a malformed run report fails the turn as AgentFailed and frees the session", async () => {
  const eukhe = await stub("eukhe");
  try {
    const session = await eukhe.session();
    await assert.rejects(collect(session.prompt("bad-report")), { $: "AgentFailed", method: "_eukhe/run_report" });
    const again = await collect(session.prompt("hi"));
    assert.deepEqual(again.at(-1), { $: "TurnEnd", stopReason: "end_turn" });
  } finally {
    await eukhe.close();
  }
});

test("eukhe extensions return parsed results and typed agent errors", async () => {
  const eukhe = await stub("eukhe");
  try {
    assert.equal(eukhe.extensions.$, "Eukhe");
    const session = await eukhe.session();
    assert.equal(await session.budget.get(), null);
    assert.deepEqual(await session.diff(), { diff: "", paths: [], skipped: [] });
    await assert.rejects(session.undo(), { $: "AgentFailed", code: -32603, data: { details: "nothing to undo", code: "nothing_to_undo" } });
    await assert.rejects(session.effects(), { $: "AgentFailed", method: "_eukhe/effects" });
    await assert.rejects(session.acceptance.get(), Unsupported);
  } finally {
    await eukhe.close();
  }
});

test("no provider login is NotLoggedIn with the login command", async () => {
  const eukhe = await stub("logged-out");
  try {
    await assert.rejects(eukhe.session(), (error: unknown) => {
      assert.ok(error instanceof NotLoggedIn);
      assert.deepEqual(error.login, {
        command: "eukhe",
        slashCommand: "/login",
        instructions: "Run eukhe in a terminal and type /login.",
      });
      return true;
    });
  } finally {
    await eukhe.close();
  }
});
