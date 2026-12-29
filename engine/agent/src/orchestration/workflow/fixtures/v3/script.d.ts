
declare const args: string;

declare const __wfLimits: Readonly<{
  size: "small" | "medium" | "large";
  concurrency: number;
  maxAgents: number;
  writers: number;
}>;

type AgentOptions = {
  label?: string;
  phase?: string;
  schema?: object;
  model?: string;
  effort?: string;
  scope?: string[];
};

type PipelineStage = (value: unknown, item: unknown, index: number) => unknown;

type AgentRequest = {
  ordinal: number;
  occurrence: number;
  prompt: string;
  options: AgentOptions;
};

type AgentAnswer = { result: unknown; cached: boolean };

type AgentWriter = {
  request: AgentRequest;
  resolve: (answer: AgentAnswer) => void;
  reject: (error: unknown) => void;
};

declare const wf: Readonly<{
  batch(request: { agents: AgentRequest[]; writing: number }): Promise<{ deferred: number[] }>;
  agent(request: AgentRequest): Promise<AgentAnswer>;
  phase(update: { title: string }): Promise<undefined>;
  log(update: { message: string }): Promise<undefined>;
  problem(update: { message: string }): Promise<undefined>;
}>;
