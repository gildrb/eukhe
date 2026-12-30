import { resolve } from "node:path";

import { AgentProcess } from "./agent.ts";
import { findEukhe, type Env } from "./discover.ts";
import { AgentFailed } from "./errors.ts";
import type { Extensions } from "./extensions.ts";
import { Session, type SessionOptions } from "./session.ts";
import { requireMinimumVersion } from "./version.ts";

export type StartOptions = {
  cwd: string;
  bin?: string;
  env?: Env;
};

export class Eukhe {
  readonly bin: string;
  readonly cwd: string;
  readonly version: string;
  readonly extensions: Extensions;
  readonly #env: Env;
  readonly #live: Set<() => Promise<void>>;
  readonly #attached = new Set<string>();
  #spare: AgentProcess | null;
  #closing: Promise<void> | undefined;

  private constructor(
    options: StartOptions & { bin: string; env: Env },
    first: AgentProcess,
    live: Set<() => Promise<void>>,
  ) {
    this.bin = options.bin;
    this.cwd = options.cwd;
    this.#env = options.env;
    this.version = first.init.agentInfo?.version ?? "unknown";
    this.extensions = first.extensions;
    this.#spare = first;
    this.#live = live;
  }

  static async start(options: StartOptions): Promise<Eukhe> {
    const cwd = resolve(options.cwd);
    const env = { ...process.env, ...options.env };
    const bin = resolve(await findEukhe(options.bin, env));
    await requireMinimumVersion(bin, cwd, env);
    const live = new Set<() => Promise<void>>();
    const first = await AgentProcess.launch(bin, cwd, env, live);
    return new Eukhe({ cwd, bin, env }, first, live);
  }

  session(options: SessionOptions = {}): Promise<Session> {
    return this.#open(options);
  }

  resume(sessionId: string, options: SessionOptions = {}): Promise<Session> {
    return this.#open(options, { sessionId });
  }

  #requireOpen(method: string): void {
    if (this.#closing !== undefined) throw new AgentFailed(method, -32600, "eukhe is closed", null);
  }

  #attach(sessionId: string, agent: AgentProcess, method: string): void {
    if (this.#attached.has(sessionId)) {
      throw new AgentFailed(method, -32600, "session is already attached", { sessionId });
    }
    this.#attached.add(sessionId);
    void agent.exited.then(() => this.#attached.delete(sessionId));
  }

  async #open(options: SessionOptions, saved?: { sessionId: string }): Promise<Session> {
    const method = saved === undefined ? "session/new" : "session/resume";
    this.#requireOpen(method);
    const agent = this.#spare ?? (await AgentProcess.launch(this.bin, this.cwd, this.#env, this.#live));
    this.#spare = null;
    try {
      this.#requireOpen(method);
      if (saved !== undefined) this.#attach(saved.sessionId, agent, method);
      const session = await Session.open(agent, this.cwd, options, saved);
      this.#requireOpen(method);
      if (saved === undefined && agent.extensions.$ === "Eukhe") this.#attach(session.id, agent, method);
      return session;
    } catch (error) {
      await agent.close();
      throw error;
    }
  }

  close(): Promise<void> {
    this.#spare = null;
    this.#closing ??= Promise.all(Array.from(this.#live, (close) => close())).then(() => undefined);
    return this.#closing;
  }
}
