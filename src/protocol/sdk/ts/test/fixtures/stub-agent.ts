#!/usr/bin/env node
import { isAbsolute } from "node:path";
import { Readable, Writable } from "node:stream";

import { agent, ndJsonStream, PROTOCOL_VERSION, RequestError, type AgentContext, type SessionConfigOption } from "@agentclientprotocol/sdk";

if (process.argv.includes("--version")) {
  console.log(process.env["STUB_VERSION"] ?? "");
  process.exit(0);
}

const mode = process.env["STUB_MODE"] ?? "plain";
const MODELS = ['["faux","faux-1"]', '["faux","faux-2"]'];
const state = {
  sessionId: `stub-${process.pid}`,
  model: MODELS[0] ?? "",
  turn: 0,
  sequence: 0,
  cancel: (): void => {},
};
const configOptions: SessionConfigOption[] = [{
  id: "model",
  name: "Model",
  type: "select",
  currentValue: state.model,
  options: MODELS.map((value) => ({ value, name: value })),
}];

const report = {
  answer: "done",
  label: "unverified",
  certified: false,
  checks: [],
  ran: [],
  unknown: [],
  left: [],
};

function update(client: AgentContext, body: Record<string, unknown>, promptTurnId = state.turn): Promise<void> {
  const update = mode === "eukhe"
    ? { ...body, _meta: { "com.eukhe": { promptTurnId, eventSequence: ++state.sequence } } }
    : body;
  return client.notify("session/update", { sessionId: state.sessionId, update });
}

const sessionParams = (params: unknown): { sessionId: string } => {
  if (typeof params === "object" && params !== null && "sessionId" in params && typeof params.sessionId === "string") {
    return { sessionId: params.sessionId };
  }
  throw RequestError.invalidParams(params);
};

const app = agent({ name: "stub" })
  .onRequest("initialize", () => ({
    protocolVersion: PROTOCOL_VERSION,
    agentCapabilities:
      mode === "eukhe"
        ? {
            sessionCapabilities: { resume: {} },
            _meta: { eukhe: { version: "1.0", features: ["run_report", "session_info", "budget", "undo", "diff", "effects"] } },
          }
        : {},
    agentInfo: { name: "stub", version: "0.0.0" },
  }))
  .onRequest("session/new", ({ params }) => {
    if (!isAbsolute(params.cwd)) throw RequestError.invalidParams(params);
    if (mode === "logged-out") {
      throw new RequestError(-32000, "Authentication required", {
        login: { command: "eukhe", slashCommand: "/login", instructions: "Run eukhe in a terminal and type /login." },
      });
    }
    return { sessionId: state.sessionId, configOptions };
  })
  .onRequest("session/resume", ({ params }) => {
    if (!isAbsolute(params.cwd)) throw RequestError.invalidParams(params);
    if (!params.sessionId.startsWith("stub-")) throw new RequestError(-32002, "Session not found");
    state.sessionId = params.sessionId;
    return { configOptions };
  })
  .onRequest("session/set_config_option", ({ params }) => {
    if ("type" in params || !MODELS.includes(params.value)) throw RequestError.invalidParams(params);
    state.model = params.value;
    return { configOptions: [] };
  })
  .onRequest("session/prompt", async ({ params, client }) => {
    const text = params.prompt.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("");
    if (params.sessionId !== state.sessionId || text === "rejected") throw RequestError.invalidParams(params);
    const promptTurnId = ++state.turn;
    const base = { ...report, sessionId: state.sessionId, promptTurnId, stopReason: "end_turn" };
    if (text === "silent") {
      const stopReason = await cancelled();
      await client.notify("_eukhe/run_report", { ...base, stopReason });
      return { stopReason };
    }
    if (text === "mixed") {
      const stray = { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "unrelated" } };
      await client.notify("session/update", { sessionId: "another", update: stray });
      await client.notify("session/update", { sessionId: state.sessionId, update: stray });
      await client.notify("_eukhe/run_report", { sessionId: "another" });
      await client.notify("_eukhe/run_report", { ...base, sessionId: "another", answer: "foreign" });
      await update(client, stray, 0);
      await update(client, stray, promptTurnId - 1);
      await client.notify("_eukhe/run_report", { ...base, promptTurnId: promptTurnId - 1, answer: "earlier" });
      await client.notify("_eukhe/run_report", { sessionId: state.sessionId, promptTurnId: promptTurnId - 1 });
      const answer = `model=${state.model}`;
      await update(client, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: answer } });
      await client.notify("session/update", {
        sessionId: state.sessionId,
        update: { ...stray, _meta: { "com.eukhe": { promptTurnId, eventSequence: state.sequence } } },
      });
      await client.notify("_eukhe/run_report", { ...base, answer });
      await client.notify("_eukhe/run_report", { ...base, answer: "duplicate" });
      await update(client, stray);
      return { stopReason: "end_turn" };
    }
    if (text === "malformed-while-running") {
      const stopped = cancelled();
      await client.notify("_eukhe/run_report", { sessionId: state.sessionId, promptTurnId });
      return { stopReason: await stopped };
    }
    const waiting = text === "wait" ? cancelled() : undefined;
    await update(client, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "thinking" } });
    if (text === "report-only") {
      await client.notify("_eukhe/run_report", base);
      return { stopReason: "end_turn" };
    }
    if (text === "failed" || text === "inconsistent") {
      await client.notify("_eukhe/run_report", { ...base, error: "provider failed", stopReason: null, answer: null });
      if (text === "failed") throw new RequestError(-32603, "provider failed", { details: "offline" });
      return { stopReason: "end_turn" };
    }
    if (text === "missing") return { stopReason: "end_turn" };
    await update(client, { sessionUpdate: "plan", entries: [{ content: "answer", priority: "high", status: "in_progress" }] });
    await update(client, { sessionUpdate: "tool_call", toolCallId: "t1", title: "python", kind: "execute", status: "pending", rawInput: { code: "1+1" } });
    await update(client, { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "in_progress" });
    await update(client, { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed", rawOutput: "2" });
    await update(client, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `model=${state.model}` } });
    const stopReason = waiting === undefined ? "end_turn" : await waiting;
    if (mode === "eukhe") {
      const sent = text === "bad-report" ? { sessionId: state.sessionId, stopReason } : { ...base, stopReason };
      await client.notify("_eukhe/run_report", sent);
    }
    return { stopReason };
  })
  .onNotification("session/cancel", () => state.cancel())
  .onRequest("_eukhe/budget/get", sessionParams, () => ({ budget: null }))
  .onRequest("_eukhe/diff", sessionParams, () => ({ diff: "", paths: [], skipped: [] }))
  .onRequest("_eukhe/undo", sessionParams, () => {
    throw new RequestError(-32603, "Internal error", { details: "nothing to undo", code: "nothing_to_undo" });
  })
  .onRequest("_eukhe/effects", sessionParams, () => ({ ran: [], unknown: "not a list" }));

function cancelled(): Promise<"cancelled"> {
  const { promise, resolve } = Promise.withResolvers<"cancelled">();
  state.cancel = () => resolve("cancelled");
  return promise;
}

app.connect(ndJsonStream(Writable.toWeb(process.stdout), Readable.toWeb(process.stdin)));
