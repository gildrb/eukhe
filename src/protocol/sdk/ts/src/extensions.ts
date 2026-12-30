import { z } from "zod";

export type { Feature } from "./errors.ts";

export type Schema = z.ZodType;
export type Output<S extends Schema> = z.output<S>;

const Advertised = z.object({
  eukhe: z.object({ version: z.string(), features: z.array(z.string()) }),
});

export type Extensions = { $: "Eukhe"; version: string; features: ReadonlySet<string> } | { $: "PlainAcp" };

export function extensionsOf(agentCapabilitiesMeta: unknown): Extensions {
  const meta = Advertised.safeParse(agentCapabilitiesMeta);
  return meta.success
    ? { $: "Eukhe", version: meta.data.eukhe.version, features: new Set(meta.data.eukhe.features) }
    : { $: "PlainAcp" };
}

export const ModelPair = z.tuple([z.string(), z.string()]);

export const RanEffect = z.object({
  id: z.string(),
  key: z.string(),
  run: z.number(),
  kind: z.enum(["shellStep", "documentAccess", "mcpCall"]),
  command: z.string(),
  classes: z.array(z.string()),
  agent: z.string().optional(),
  sessionId: z.string(),
  atMs: z.number(),
});
export type RanEffect = z.output<typeof RanEffect>;

export const UnknownEffect = z.object({
  id: z.string(),
  kind: z.enum(["tool", "request", "job", "write", "spawn", "fire", "message"]),
  what: z.string(),
  at: z.number(),
  cause: z.string().optional(),
  settledRun: z.number().optional(),
  resolution: z.enum(["ran", "notRun"]).optional(),
});
export type UnknownEffect = z.output<typeof UnknownEffect>;

const AcceptanceLabel = z.enum([
  "verified",
  "failed",
  "unverified",
  "checks_passed_unconfined",
  "checks_passed_not_certified",
]);

const CheckVerdict = z.enum(["confirmed", "refuted", "broken", "unjudged"]);
export type CheckVerdict = z.output<typeof CheckVerdict>;

export const ReportCheck = z.object({
  kind: z.enum(["command", "judge", "until", "intent"]),
  text: z.string(),
  verdict: CheckVerdict.nullable(),
  summary: z.string().nullable(),
});
export type ReportCheck = z.output<typeof ReportCheck>;

const AttackMark = z.object({
  outcome: z.enum(["survived", "fails", "clean", "unrun"]),
  at: z.number(),
  path: z.string().optional(),
  witness: z.string().optional(),
  required: z.string().optional(),
  got: z.string().optional(),
  note: z.string(),
  attackedAt: z.number(),
});
export type AttackMark = z.output<typeof AttackMark>;

const Survivor = z.looseObject({
  path: z.string(),
  line: z.number(),
  change: z.string(),
});
export type Survivor = z.output<typeof Survivor>;

const CheckResult = z.looseObject({
  verdict: CheckVerdict,
  at: z.number(),
  summary: z.string(),
  evidence: z.string(),
  judgedAt: z.number(),
});
export type CheckResult = z.output<typeof CheckResult>;

const StrengthMark = z.looseObject({
  caught: z.number(),
  ran: z.number(),
  planned: z.number(),
  at: z.number(),
  survivors: z.array(Survivor).optional(),
  note: z.string().optional(),
  measuredAt: z.number(),
});
export type StrengthMark = z.output<typeof StrengthMark>;

export const RunReportNotification = z.object({
  sessionId: z.string(),
  promptTurnId: z.number(),
  stopReason: z.enum(["end_turn", "max_tokens", "max_turn_requests", "refusal", "cancelled"]).nullable(),
  error: z.string().optional(),
  answer: z.string().nullable(),
  label: AcceptanceLabel.nullable(),
  certified: z.boolean(),
  state: z.number().optional(),
  revision: z.number().optional(),
  attacks: z.array(AttackMark).optional(),
  checks: z.array(ReportCheck),
  ran: z.array(RanEffect),
  unknown: z.array(UnknownEffect),
  left: z.array(z.string()),
  unreadable: z.array(z.enum(["acceptance", "effects", "left"])).optional(),
});
export type RunReport = Omit<z.output<typeof RunReportNotification>, "sessionId">;

const Limit = z.union([z.number(), z.literal("unlimited")]);
export type BudgetLimits = {
  costMicros?: number | "unlimited";
  tokens?: number | "unlimited";
  timeMs?: number | "unlimited";
  toolCalls?: number | "unlimited";
  requests?: number | "unlimited";
};
export type BudgetAmounts = {
  costMicros?: number;
  tokens?: number;
  timeMs?: number;
  toolCalls?: number;
  requests?: number;
};

const Amounts = z.looseObject({
  costMicros: z.number().optional(),
  tokens: z.number().optional(),
  timeMs: z.number().optional(),
  toolCalls: z.number().optional(),
  requests: z.number().optional(),
});

export const BudgetReport = z.looseObject({
  sessionId: z.string(),
  agentSessionId: z.string(),
  limits: z.looseObject({
    costMicros: Limit.optional(),
    tokens: Limit.optional(),
    timeMs: Limit.optional(),
    toolCalls: Limit.optional(),
    requests: Limit.optional(),
  }),
  free: Amounts,
  held: Amounts,
  spent: Amounts,
  lent: Amounts,
  over: Amounts,
  phase: z.enum(["working", "wrap_up", "exhausted"]),
  short: z.string().optional(),
  deadlineMs: z.number().optional(),
});
export type BudgetReport = z.output<typeof BudgetReport>;

export const Budget = z.object({ budget: BudgetReport.nullable() }).transform((result) => result.budget);
export type Budget = z.output<typeof Budget>;

export type CheckSpec =
  | { kind: "command"; command: string; expect?: number; timeoutMs?: number; protect?: string[]; strength?: number }
  | { kind: "judge"; condition: string; evidence?: string[]; model?: string }
  | { kind: "until"; command: string; timeoutMs?: number; strength?: number }
  | { kind: "intent"; model?: string };

const AcceptanceCheck = z.looseObject({
  spec: z.looseObject({ kind: z.string() }),
  result: CheckResult.optional(),
  strength: StrengthMark.optional(),
});
export type AcceptanceCheck = z.output<typeof AcceptanceCheck>;

export const AcceptanceState = z.looseObject({
  label: AcceptanceLabel,
  state: z.number(),
  attacks: z.array(AttackMark).optional(),
  revision: z.number(),
  checks: z.array(AcceptanceCheck),
  claimed: z.unknown(),
  tries: z.number(),
  maxReturns: z.number(),
});
export type AcceptanceState = z.output<typeof AcceptanceState>;

export const Acceptance = z.object({ acceptance: AcceptanceState }).transform((result) => result.acceptance);
export type Acceptance = z.output<typeof Acceptance>;

export type AcceptanceOptions = { maxReturns?: number; intent?: boolean };

export const Undo = z.object({
  restored: z.array(z.string()),
  turn: z.number(),
  left: z.number(),
  notUndone: z.array(RanEffect),
});
export type Undo = z.output<typeof Undo>;

export const Diff = z.object({ diff: z.string(), paths: z.array(z.string()), skipped: z.array(z.string()) });
export type Diff = z.output<typeof Diff>;

export const Effects = z.object({ ran: z.array(RanEffect), unknown: z.array(UnknownEffect) });
export type Effects = z.output<typeof Effects>;
