// What surrounds the prelude in a workflow's source (mod.rs `source`): the names the tool
// declares before it, and the `wf.*` host globals behind the script API (globals.rs). The code
// mode sandbox calls a global with one JSON argument and resolves with its JSON answer.

/** The run's `args` text (empty when the call gave none). */
declare const args: string;

/** The run's scheduling preset and effective concurrency. */
declare const __wfLimits: Readonly<{
  size: "small" | "medium" | "large";
  concurrency: number;
  /** Writing concurrency in owned scope; zero for a read-only session. */
  writers: number;
}>;

/** The options of one agent; the host refuses other keys and empty strings (`agent_options`). */
type AgentOptions = {
  label?: string;
  phase?: string;
  /** A JSON Schema object the answer follows. */
  schema?: object;
  model?: string;
  effort?: string;
  /** The files and directories a writing agent writes, relative to the workspace (or absolute under it); none: a read-only agent. */
  scope?: string[];
};

/** One stage of `pipeline`: the previous stage's value, the item, and the item's index. */
type PipelineStage = (value: unknown, item: unknown, index: number) => unknown;

/** One `agent()` call as the host reads it. */
type AgentRequest = {
  ordinal: number;
  /** How many earlier calls had the same prompt and options. */
  occurrence: number;
  prompt: string;
  options: AgentOptions;
};

/** What the host answers for one agent. */
type AgentAnswer = { result: unknown; cached: boolean; ok: boolean };

/** A writing agent waiting for its batch to start. */
type AgentWriter = {
  request: AgentRequest;
  resolve: (answer: AgentAnswer) => void;
  reject: (error: unknown) => void;
};

type BatchWaiter =
  | { kind: "slots"; group: AgentWriter[] }
  | { kind: "budget"; group: AgentWriter[]; settled: number };

declare const wf: Readonly<{
  /**
   * Checks the whole writing group's scopes before reserving its next
   * budget-fitting wave. All agents share the run concurrency queue.
   * Active readers and writers can release budget; their settlement wakes
   * a deferred group. `slots` bounds the next wave by run concurrency.
   */
  batch(request: { agents: AgentRequest[]; active: number; slots: number }): Promise<{ running: number[]; deferred: number[] }>;
  /** Runs (or serves from an earlier run) the agent of the `ordinal`th call. */
  agent(request: AgentRequest): Promise<AgentAnswer>;
  phase(update: { title: string }): Promise<undefined>;
  log(update: { message: string }): Promise<undefined>;
  /** Records why part of the run became `null` or threw: the run's log and its report's problems. */
  problem(update: { message: string }): Promise<undefined>;
}>;
