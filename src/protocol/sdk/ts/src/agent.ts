import { spawn, type ChildProcessByStdio } from "node:child_process";
import { once } from "node:events";
import { createRequire } from "node:module";
import { Readable, Writable } from "node:stream";
import { setTimeout as sleep } from "node:timers/promises";

import {
  client,
  ndJsonStream,
  PROTOCOL_VERSION,
  RequestError,
  type AgentRequestMethod,
  type AgentRequestParamsByMethod,
  type AgentRequestResponsesByMethod,
  type ClientConnection,
  type InitializeResponse,
  type SessionNotification,
} from "@agentclientprotocol/sdk";
import { z } from "zod";

import type { Env } from "./discover.ts";
import { AgentExited, AgentFailed, NotInstalled, NotLoggedIn, type EukheFailure, type Login } from "./errors.ts";
import { extensionsOf, type Extensions, type Feature } from "./extensions.ts";

export type Inbound =
  | { $: "Update"; notification: SessionNotification }
  | { $: "RunReport"; params: unknown };

type Exit = { exitCode: number | null; signal: string | null };

const STDERR_TAIL = 4096;
const EXIT_GRACE_MS = 3000;

const SDK_VERSION = z
  .object({ version: z.string() })
  .parse(createRequire(import.meta.url)("../package.json")).version;

export class AgentProcess {
  readonly bin: string;
  readonly init: InitializeResponse;
  readonly extensions: Extensions;
  readonly close: () => Promise<void>;
  readonly #connection: ClientConnection;
  readonly exited: Promise<Exit>;
  readonly #stderr: { text: string };
  readonly #inbox: { deliver: (inbound: Inbound) => void };

  private constructor(fields: {
    bin: string;
    init: InitializeResponse;
    close: () => Promise<void>;
    connection: ClientConnection;
    exit: Promise<Exit>;
    stderr: { text: string };
    inbox: { deliver: (inbound: Inbound) => void };
  }) {
    this.bin = fields.bin;
    this.init = fields.init;
    this.extensions = extensionsOf(fields.init.agentCapabilities?._meta);
    this.close = fields.close;
    this.#connection = fields.connection;
    this.exited = fields.exit;
    this.#stderr = fields.stderr;
    this.#inbox = fields.inbox;
  }

  static async launch(bin: string, cwd: string, env: Env, live: Set<() => Promise<void>>): Promise<AgentProcess> {
    const child = spawn(bin, ["acp"], { cwd, env, stdio: ["pipe", "pipe", "pipe"] });
    const stderr = { text: "" };
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk: string) => {
      stderr.text = (stderr.text + chunk).slice(-STDERR_TAIL);
    });
    const exited = Promise.withResolvers<Exit>();
    let connection: ClientConnection | undefined;
    let stopping: Promise<void> | undefined;
    const close = (): Promise<void> => {
      stopping ??= stop(child, connection, exit);
      return stopping;
    };
    live.add(close);
    child.once("close", (exitCode, signal) => {
      live.delete(close);
      exited.resolve({ exitCode, signal });
    });
    const exit = exited.promise;
    try {
      await once(child, "spawn");
    } catch (error) {
      throw spawnFailure(bin, error);
    }
    if (stopping !== undefined) {
      const { exitCode, signal } = await exit;
      throw new AgentExited(exitCode, signal, stderr.text.trim());
    }
    const inbox: { deliver: (inbound: Inbound) => void } = { deliver: () => {} };
    connection = client({ name: "eukhe-sdk" })
      .onNotification("session/update", ({ params }) => inbox.deliver({ $: "Update", notification: params }))
      .onNotification("_eukhe/run_report", (params) => params, ({ params }) => {
        inbox.deliver({ $: "RunReport", params });
      })
      .connect(ndJsonStream(Writable.toWeb(child.stdin), Readable.toWeb(child.stdout)));
    try {
      const init = await connection.agent.request("initialize", {
        protocolVersion: PROTOCOL_VERSION,
        clientCapabilities: {},
        clientInfo: { name: "eukhe-sdk", title: "eukhe SDK", version: SDK_VERSION },
      });
      return new AgentProcess({ bin, init, close, connection, exit, stderr, inbox });
    } catch (error) {
      const failure = await failureOf("initialize", error, { bin, exit, stderr });
      await close();
      throw failure;
    }
  }

  serves(feature: Feature): boolean {
    switch (this.extensions.$) {
      case "Eukhe":
        return this.extensions.features.has(feature);
      case "PlainAcp":
        return false;
      default: {
        const _: never = this.extensions;
        return _;
      }
    }
  }

  listen(deliver: (inbound: Inbound) => void): void {
    this.#inbox.deliver = deliver;
  }

  async request<M extends AgentRequestMethod>(
    method: M,
    params: AgentRequestParamsByMethod[M],
  ): Promise<AgentRequestResponsesByMethod[M]> {
    try {
      return await this.#connection.agent.request(method, params);
    } catch (error) {
      throw await this.#failure(method, error);
    }
  }

  async extension<S extends z.ZodType>(method: string, params: Record<string, unknown>, schema: S): Promise<z.output<S>> {
    let result: unknown;
    try {
      result = await this.#connection.agent.request<unknown>(method, params);
    } catch (error) {
      throw await this.#failure(method, error);
    }
    const parsed = schema.safeParse(result);
    if (!parsed.success) throw new AgentFailed(method, INVALID_RESULT, z.prettifyError(parsed.error), result);
    return parsed.data;
  }

  async cancel(sessionId: string): Promise<void> {
    try {
      await this.#connection.agent.notify("session/cancel", { sessionId });
    } catch (error) {
      throw await this.#failure("session/cancel", error);
    }
  }

  #failure(method: string, error: unknown): Promise<EukheFailure> {
    return failureOf(method, error, { bin: this.bin, exit: this.exited, stderr: this.#stderr });
  }
}

async function failureOf(
  method: string,
  error: unknown,
  agent: { bin: string; exit: Promise<Exit>; stderr: { text: string } },
): Promise<EukheFailure> {
  if (error instanceof RequestError) {
    return error.code === AUTH_REQUIRED
      ? new NotLoggedIn(loginOf(error.data, error.message, agent.bin))
      : new AgentFailed(method, error.code, error.message, error.data);
  }
  const exit = await exitWithin(agent.exit);
  if (exit !== null) return new AgentExited(exit.exitCode, exit.signal, agent.stderr.text.trim());
  return new AgentFailed(method, INTERNAL_ERROR, error instanceof Error ? error.message : String(error), error);
}

const AUTH_REQUIRED = -32000;
const INTERNAL_ERROR = -32603;
const INVALID_RESULT = -32602;

const AuthErrorData = z.object({
  login: z.object({ command: z.string(), slashCommand: z.string().nullable(), instructions: z.string() }),
});

function loginOf(data: unknown, message: string, bin: string): Login {
  const named = AuthErrorData.safeParse(data);
  return named.success ? named.data.login : { command: bin, slashCommand: null, instructions: message };
}

function spawnFailure(bin: string, error: unknown): Error {
  const code = z.object({ code: z.string() }).safeParse(error);
  if (code.success && (code.data.code === "ENOENT" || code.data.code === "EACCES")) return new NotInstalled([bin]);
  return error instanceof Error ? error : new Error(String(error));
}

async function stop(
  child: ChildProcessByStdio<Writable, Readable, Readable>,
  connection: ClientConnection | undefined,
  exit: Promise<Exit>,
): Promise<void> {
  connection?.close();
  child.stdin.end();
  const signals: readonly NodeJS.Signals[] = ["SIGTERM", "SIGKILL"];
  for (const signal of signals) {
    if ((await exitWithin(exit)) !== null) return;
    child.kill(signal);
  }
  await exit;
}

function exitWithin(exit: Promise<Exit>): Promise<Exit | null> {
  return Promise.race([exit, sleep(EXIT_GRACE_MS, null, { ref: false })]);
}
