import type { McpServer, SessionConfigOption, StopReason } from "@agentclientprotocol/sdk";
import { z } from "zod";

import type { AgentProcess, Inbound } from "./agent.ts";
import { AgentFailed, TurnInProgress, UnknownModel, Unsupported } from "./errors.ts";
import { eventsOfUpdate, type EukheEvent } from "./events.ts";
import * as ext from "./extensions.ts";

export type SessionOptions = {
  model?: string;
  mcpServers?: McpServer[];
};

type TurnResult = { $: "Ended"; stopReason: StopReason } | { $: "Failed"; error: unknown };
type TurnItem = TurnResult | { $: "Event"; event: EukheEvent } | { $: "Interrupted" };
type Stream = AsyncGenerator<EukheEvent, void, undefined>;

type ActiveTurn = { mailbox: Mailbox; done: Promise<void> } & (
  | { $: "Running" }
  | { $: "Cancelling"; sent: Promise<void> }
);

export class Session {
  readonly id: string;
  readonly #agent: AgentProcess;
  #turn: ActiveTurn | null = null;
  #nextTurnId = 1;

  private constructor(id: string, agent: AgentProcess) {
    this.id = id;
    this.#agent = agent;
    const correlated = agent.extensions.$ === "Eukhe" && agent.extensions.features.has("session_info");
    agent.listen((inbound) => {
      this.#turn?.mailbox.receive(inbound, id, this.#nextTurnId, correlated);
    });
  }

  static async open(
    agent: AgentProcess,
    cwd: string,
    options: SessionOptions,
    saved?: { sessionId: string },
  ): Promise<Session> {
    const params = { cwd, mcpServers: options.mcpServers ?? [] };
    const created = saved === undefined
      ? await agent.request("session/new", params)
      : { ...await agent.request("session/resume", { ...params, sessionId: saved.sessionId }), sessionId: saved.sessionId };
    const session = new Session(created.sessionId, agent);
    if (options.model !== undefined) await session.#chooseModel(options.model, created.configOptions ?? []);
    return session;
  }

  prompt(text: string): Stream {
    const mailbox = new Mailbox();
    const stream = this.#events(text, mailbox);
    const prompt = {
      next: () => stream.next(),
      return(value: void | PromiseLike<void>) {
        mailbox.push({ $: "Interrupted" });
        return stream.return(value);
      },
      throw(error: unknown) {
        mailbox.push({ $: "Interrupted" });
        return stream.throw(error);
      },
      [Symbol.asyncIterator]() {
        return this;
      },
      async [Symbol.asyncDispose]() {
        await this.return(undefined);
      },
    };
    return prompt;
  }

  async *#events(text: string, mailbox: Mailbox): Stream {
    if (this.#turn !== null) throw new TurnInProgress();
    this.#turn = { $: "Running", mailbox, done: this.#request(text, mailbox) };
    let visible = false;
    try {
      for (;;) {
        const item = await mailbox.take();
        switch (item.$) {
          case "Event":
            if (item.event.$ === "Text" && item.event.text.trim() !== "") visible = true;
            yield item.event;
            break;
          case "Interrupted":
            return;
          case "Failed":
          case "Ended": {
            const report = mailbox.report;
            if (report !== null && !(report instanceof AgentFailed)) {
              if (!visible && item.$ === "Ended" && report.stopReason === "end_turn"
                && item.stopReason === "end_turn" && report.error === undefined && report.answer?.trim()) {
                yield { $: "Text", text: report.answer };
              }
              yield { $: "RunReport", report };
            }
            if (item.$ === "Failed") throw item.error;
            if (report instanceof AgentFailed) throw report;
            if (report === null && this.#agent.serves("run_report")) {
              throw new AgentFailed("_eukhe/run_report", -32602, "missing turn report", null);
            }
            if (report !== null && (report.stopReason !== item.stopReason || report.error !== undefined)) {
              throw new AgentFailed("_eukhe/run_report", -32602, report.error ?? "inconsistent stop reason", report);
            }
            yield { $: "TurnEnd", stopReason: item.stopReason };
            return;
          }
          default: {
            const _: never = item;
            return _;
          }
        }
      }
    } finally {
      if (this.#turn?.mailbox === mailbox) await this.cancel();
    }
  }

  async #request(text: string, mailbox: Mailbox): Promise<void> {
    let result: TurnResult;
    try {
      const { stopReason } = await this.#agent.request("session/prompt", {
        sessionId: this.id, prompt: [{ type: "text", text }],
      });
      result = { $: "Ended", stopReason };
    } catch (error) {
      result = { $: "Failed", error };
    }
    if (result.$ === "Ended" || mailbox.report !== null || mailbox.sequence !== undefined) this.#nextTurnId++;
    this.#turn = null;
    mailbox.push(result);
  }

  async cancel(): Promise<void> {
    const turn = this.#turn;
    if (turn === null) return;
    if (turn.$ === "Cancelling") {
      await turn.sent;
    } else if (turn.mailbox.report === null || turn.mailbox.report instanceof AgentFailed) {
      const sent = this.#agent.cancel(this.id);
      this.#turn = { $: "Cancelling", mailbox: turn.mailbox, done: turn.done, sent };
      await sent;
    }
    await turn.done;
  }

  readonly budget = {
    get: (): Promise<ext.Budget> => this.#extension("budget", "_eukhe/budget/get", {}, ext.Budget),
    set: (limits: ext.BudgetLimits, scope: "run" | "standing" = "run"): Promise<ext.Budget> =>
      this.#extension("budget", "_eukhe/budget/set", { limits, standing: scope === "standing" }, ext.Budget),
    add: (amounts: ext.BudgetAmounts): Promise<ext.Budget> =>
      this.#extension("budget", "_eukhe/budget/add", { amounts }, ext.Budget),
  };

  readonly acceptance = {
    get: (): Promise<ext.Acceptance> => this.#extension("acceptance", "_eukhe/acceptance/get", {}, ext.Acceptance),
    set: (checks: readonly ext.CheckSpec[], options: ext.AcceptanceOptions = {}): Promise<ext.Acceptance> =>
      this.#extension("acceptance", "_eukhe/acceptance/set", { checks, ...options }, ext.Acceptance),
  };

  undo(): Promise<ext.Undo> {
    return this.#extension("undo", "_eukhe/undo", {}, ext.Undo);
  }

  diff(scope: "turn" | "all" = "turn"): Promise<ext.Diff> {
    return this.#extension("diff", "_eukhe/diff", { scope }, ext.Diff);
  }

  effects(): Promise<ext.Effects> {
    return this.#extension("effects", "_eukhe/effects", {}, ext.Effects);
  }

  async close(): Promise<void> {
    await this.#agent.close();
  }

  async #extension<S extends ext.Schema>(
    feature: ext.Feature,
    method: string,
    params: Record<string, unknown>,
    schema: S,
  ): Promise<ext.Output<S>> {
    if (!this.#agent.serves(feature)) throw new Unsupported(feature);
    return this.#agent.extension(method, { ...params, sessionId: this.id }, schema);
  }

  async #chooseModel(model: string, configOptions: readonly SessionConfigOption[]): Promise<void> {
    const picker = configOptions.find((option) => option.id === "model");
    if (picker === undefined || picker.type !== "select") throw new Unsupported("model");
    const choices = picker.options
      .flatMap((entry) => ("group" in entry ? entry.options : [entry]))
      .map((choice) => ({ value: choice.value, label: modelLabel(choice.value) }));
    const match = choices.find((choice) => choice.value === model || choice.label === model);
    if (match === undefined) throw new UnknownModel(model, choices.map((choice) => choice.label));
    await this.#agent.request("session/set_config_option", { sessionId: this.id, configId: "model", value: match.value });
  }
}

function modelLabel(value: string): string {
  const pair = ext.ModelPair.safeParse(parseJson(value));
  return pair.success ? `${pair.data[0]}/${pair.data[1]}` : value;
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

const Correlation = z.object({ promptTurnId: z.number(), eventSequence: z.number().optional() });

class Mailbox {
  readonly #items: TurnItem[] = [];
  #waiter: ((item: TurnItem) => void) | undefined;
  sequence: number | undefined;
  report: ext.RunReport | AgentFailed | null = null;

  receive(inbound: Inbound, sessionId: string, turnId: number, correlated: boolean): void {
    if (this.report !== null) return;
    switch (inbound.$) {
      case "Update": {
        if (inbound.notification.sessionId !== sessionId) return;
        const { update } = inbound.notification;
        const meta = update._meta?.["com.eukhe"];
        if (correlated || meta !== undefined) {
          const parsed = Correlation.safeParse(meta);
          if (!parsed.success || parsed.data.promptTurnId !== turnId) return;
          const sequence = parsed.data.eventSequence;
          if (sequence !== undefined) {
            if (this.sequence !== undefined && sequence <= this.sequence) return;
            this.sequence = sequence;
          }
        }
        for (const event of eventsOfUpdate(update)) this.push({ $: "Event", event });
        return;
      }
      case "RunReport": {
        const { params } = inbound;
        if (typeof params !== "object" || params === null || !("sessionId" in params) || params.sessionId !== sessionId) return;
        if ("promptTurnId" in params && typeof params.promptTurnId === "number" && params.promptTurnId !== turnId) return;
        const parsed = ext.RunReportNotification.safeParse(params);
        if (!parsed.success) {
          this.report = new AgentFailed("_eukhe/run_report", -32602, z.prettifyError(parsed.error), params);
          this.push({ $: "Failed", error: this.report });
          return;
        }
        const { sessionId: _, ...report } = parsed.data;
        this.report = report;
        return;
      }
      default: {
        const _: never = inbound;
        return _;
      }
    }
  }

  push(item: TurnItem): void {
    const waiter = this.#waiter;
    if (waiter === undefined) this.#items.push(item);
    else {
      this.#waiter = undefined;
      waiter(item);
    }
  }

  take(): Promise<TurnItem> {
    const item = this.#items.shift();
    if (item !== undefined) return Promise.resolve(item);
    const { promise, resolve } = Promise.withResolvers<TurnItem>();
    this.#waiter = resolve;
    return promise;
  }
}
