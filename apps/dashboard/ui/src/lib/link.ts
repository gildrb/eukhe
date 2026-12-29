import { adoptToken, forgetToken, pairingToken, takeFromAddress } from "./pairing.ts";
import { store, type State } from "./store.ts";
import type {
  AgentState,
  Message,
  OpenReply,
  ServerFrame,
  SessionEvent,
  SessionRow,
  TextReply,
} from "./types.ts";

const FRAME_RING = 2000;
const BACKOFF_START_MS = 500;
const BACKOFF_MAX_MS = 5000;

type Waiter = { resolve: (data: unknown) => void; reject: (error: Error) => void };
type FrameType = ServerFrame["type"];
type FrameOf<T extends FrameType> = Extract<ServerFrame, { type: T }>;

let socket: WebSocket | null = null;
let nextId = 1;
let delay = BACKOFF_START_MS;
let retryTimer = 0;
let frameSeq = 0;
const pending = new Map<number, Waiter>();
const listeners = new Set<(frame: ServerFrame) => void>();
const readyListeners = new Set<() => void>();

function setLink(patch: Partial<State["link"]>) {
  store.set((state) => ({ link: { ...state.link, ...patch } }));
}

function record(dir: "in" | "out", frame: Record<string, unknown>) {
  const { frames } = store.get();
  frameSeq += 1;
  const type =
    typeof frame.type === "string" ? frame.type : typeof frame.op === "string" ? frame.op : "?";
  frames.push({ seq: frameSeq, at: Date.now(), dir, type, data: frame });
  if (frames.length > FRAME_RING) frames.splice(0, frames.length - FRAME_RING);
  store.set({ framesSeq: frameSeq });
}

function ready() {
  for (const listener of readyListeners) listener();
}

type Guard<T> = (value: unknown) => value is T;

const text = (value: unknown): value is string => typeof value === "string";
const numeric = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);
const flag = (value: unknown): value is boolean => typeof value === "boolean";
const present = (value: unknown): value is unknown => value !== undefined;
const optional =
  <T>(test: Guard<T>): Guard<T | undefined> =>
  (value): value is T | undefined =>
    value === undefined || test(value);
const nullable =
  <T>(test: Guard<T>): Guard<T | null> =>
  (value): value is T | null =>
    value === null || test(value);
const list =
  <T>(test: Guard<T>): Guard<T[]> =>
  (value): value is T[] =>
    Array.isArray(value) && value.every(test);

function oneOf<const T extends string | number>(...items: T[]): Guard<T> {
  return (value): value is T => items.some((item) => item === value);
}

function either<A, B>(a: Guard<A>, b: Guard<B>): Guard<A | B> {
  return (value): value is A | B => a(value) || b(value);
}

// Keep extension fields on the original JSON object; check only the dashboard contract.
function shape<T extends object>(fields: { [K in keyof T]-?: Guard<T[K]> }): Guard<T> {
  return (value): value is T => {
    if (!value || typeof value !== "object" || Array.isArray(value)) return false;
    for (const key in fields) {
      if (!fields[key](Reflect.get(value, key))) return false;
    }
    return true;
  };
}

function reply<T>(valid: Guard<T>) {
  return (value: unknown): T => {
    if (!valid(value)) throw new Error("Invalid dashboard reply.");
    return value;
  };
}

const model = shape({ provider: text, id: text, name: optional(text), modelId: optional(text) });
const queueItems = list(shape({ text }));
const queue = shape({ queuedCount: numeric, steering: queueItems, followUps: queueItems });
const contextUsage = shape({ tokens: numeric, contextWindow: numeric, percent: optional(numeric) });
const loop = shape({
  phase: either(
    shape({ state: oneOf("off", "armed", "turn", "judging", "paused") }),
    shape({
      state: oneOf("ended"),
      end: oneOf(
        "satisfied",
        "check_broke",
        "out_of_turns",
        "out_of_time",
        "turns_failed",
        "out_of_budget",
        "stopped",
      ),
    }),
  ),
  iteration: numeric,
  remaining: optional(numeric),
  deadlineMs: optional(numeric),
  condition: optional(shape({ command: text, until: flag, stated: optional(flag) })),
  prompt: text,
  failures: numeric,
  lastCheck: optional(
    shape({
      iteration: numeric,
      evidence: either(
        shape({ kind: oneOf("no_status", "timed_out", "spawn_failed", "cancelled", "unruled") }),
        either(
          shape({ kind: oneOf("exited"), code: numeric }),
          shape({ kind: oneOf("ruled"), met: flag }),
        ),
      ),
    }),
  ),
  limit: optional(
    either(
      shape({ kind: oneOf("iterations"), iterations: numeric }),
      shape({ kind: oneOf("duration"), durationMs: numeric }),
    ),
  ),
  startedAtMs: optional(numeric),
  verdict: optional(oneOf(0, 1, 2, 3)),
  message: optional(text),
});
const state: Guard<AgentState> = shape({
  cwd: optional(text),
  model: optional(nullable(model)),
  thinkingLevel: optional(text),
  availableThinkingLevels: optional(list(text)),
  availableServiceTiers: optional(list(text)),
  serviceTier: optional(nullable(text)),
  isStreaming: optional(flag),
  isCompacting: optional(flag),
  steeringMode: optional(text),
  followUpMode: optional(text),
  sessionName: optional(nullable(text)),
  autoCompactionEnabled: optional(flag),
  sessionActions: optional(queue),
  scopedModels: optional(list(shape({ model }))),
  contextUsage: optional(contextUsage),
  loop: optional(nullable(loop)),
});
const block = either(
  either(shape({ type: oneOf("text"), text }), shape({ type: oneOf("thinking"), thinking: text })),
  either(
    shape({ type: oneOf("image"), data: text, mimeType: text }),
    shape({ type: oneOf("toolCall"), id: text, name: text, arguments: present }),
  ),
);
const message: Guard<Message> = shape({
  role: oneOf(
    "user",
    "assistant",
    "toolResult",
    "custom",
    "bashExecution",
    "compactionSummary",
    "branchSummary",
  ),
  content: optional(either(text, list(block))),
  timestamp: optional(either(numeric, text)),
  usage: optional(
    shape({
      input: numeric,
      output: numeric,
      cacheRead: optional(numeric),
      cacheWrite: optional(numeric),
    }),
  ),
  timing: optional(shape({ firstTokenMs: optional(numeric), lastTokenMs: optional(numeric) })),
  durationMs: optional(numeric),
  stopReason: optional(text),
  errorMessage: optional(text),
  model: optional(text),
  responseModel: optional(text),
  admissionId: optional(text),
  details: optional(shape({ admissionId: optional(text) })),
  toolCallId: optional(text),
  isError: optional(flag),
  customType: optional(text),
  display: optional(flag),
  command: optional(text),
  output: optional(text),
  exitCode: optional(numeric),
  cancelled: optional(flag),
  summary: optional(text),
});
const cursorShape = shape({ generation: text, sequence: numeric });
const memoryLevel = either(
  shape({ kind: oneOf("message"), message: shape({ id: numeric, date: text, text }) }),
  shape({
    kind: oneOf("lines"),
    nodes: list(
      shape({
        id: numeric,
        count: numeric,
        firstDate: optional(text),
        lastDate: optional(text),
        summary: optional(nullable(text)),
      }),
    ),
  }),
);
const memoryStatus = shape({
  messages: numeric,
  lines: numeric,
  viewBytes: numeric,
  unsummarized: optional(numeric),
  running: optional(numeric),
  model: optional(nullable(text)),
  lastError: optional(nullable(text)),
});

export const replies = {
  sessions: reply<SessionRow[]>(
    list(shape({ id: text, path: text, cwd: text, title: text, modified: text })),
  ),
  open: reply<OpenReply>(
    shape({
      session: shape({ id: text, path: text }),
      state: nullable(state),
      summary: nullable(shape({ sessionName: optional(text), admission: optional(text) })),
      messages: nullable(list(message)),
      cursor: nullable(cursorShape),
      replay: nullable(oneOf("complete", "partial", "unavailable")),
    }),
  ),
  state: reply(nullable(state)),
  tree: reply(nullable(shape({ leafId: optional(nullable(text)) }))),
  fork: reply(nullable(shape({ cancelled: optional(flag) }))),
  session: reply(nullable(shape({ sessionId: optional(text) }))),
  file: reply(shape({ name: text, mimeType: text, data: text })),
  compact: reply(nullable(shape({ tokensBefore: optional(numeric) }))),
  models: reply(nullable(shape({ models: optional(list(model)) }))),
  mutation: reply(nullable(shape({ status: optional(text) }))),
  text: reply<TextReply>(shape({ text })),
  cvars: reply(nullable(shape({ values: optional(list(shape({ id: text, value: present }))) }))),
  memory: reply(
    nullable(
      shape({ tree: optional(shape({ status: optional(memoryStatus), level: memoryLevel })) }),
    ),
  ),
  stats: reply(
    nullable(
      shape({
        cost: numeric,
        totalMessages: numeric,
        contextUsage: optional(contextUsage),
        tokens: shape({ input: numeric, output: numeric, cacheRead: numeric, cacheWrite: numeric }),
      }),
    ),
  ),
};

const update = optional(shape({ type: text, delta: optional(text) }));
const check = shape({
  child: text,
  place: oneOf("checkout", "integration"),
  command: text,
  elapsedMs: numeric,
  phase: either(
    shape({ kind: oneOf("running"), lastLine: nullable(text) }),
    shape({
      kind: oneOf("ended"),
      lastLines: list(text),
      outcome: either(
        shape({ kind: oneOf("passed", "timedOut") }),
        shape({ kind: oneOf("failed"), code: nullable(numeric) }),
      ),
    }),
  ),
});
const events = {
  agent_start: present,
  agent_end: present,
  turn_start: present,
  turn_end: shape({ error: optional(text) }),
  prompt_progress: shape({
    progress: shape({ processed: numeric, total: numeric, cache: numeric, timeMs: numeric }),
  }),
  message_start: shape({ message, assistantMessageEvent: update }),
  message_update: shape({
    message,
    assistantMessageEvent: update,
    outputTokens: optional(numeric),
  }),
  message_end: shape({ message }),
  tool_execution_start: shape({ toolCallId: text, toolName: text, args: present }),
  tool_execution_update: shape({
    toolCallId: text,
    toolName: text,
    args: present,
    partialResult: present,
  }),
  tool_execution_end: shape({ toolCallId: text, toolName: text, result: present, isError: flag }),
  auto_retry_start: shape({
    attempt: numeric,
    maxAttempts: optional(numeric),
    delayMs: numeric,
    errorMessage: text,
    backupModel: optional(text),
  }),
  auto_retry_end: shape({ success: flag, finalError: optional(text) }),
  compaction_start: shape({ reason: text }),
  compaction_summary_delta: shape({ delta: text }),
  compaction_end: shape({
    aborted: optional(flag),
    errorMessage: optional(text),
    result: optional(shape({ summary: optional(text) })),
  }),
  session_info_changed: shape({ name: optional(nullable(text)) }),
  service_tier_changed: shape({ serviceTier: text }),
  session_action_update: shape({ actions: queue }),
  loop_update: shape({ loop }),
  budget_update: shape({ budget: present }),
  check_update: shape({ check, text }),
  chat_turn_wait: shape({ waiting: flag }),
  memory_update: shape({ update: present }),
  bash_start: shape({ command: text }),
  bash_output: shape({ chunk: text }),
  bash_end: shape({ errorMessage: optional(text) }),
  refine_complete: present,
  refine_failed: shape({ error: text }),
  python_sent_agent_message: present,
  ran_effects_update: shape({ effects: list(present) }),
  run_report: shape({ ran: list(present), unknown: list(present) }),
} satisfies Record<SessionEvent["type"], Guard<unknown>>;

function eventType(type: unknown): type is SessionEvent["type"] {
  return typeof type === "string" && Object.hasOwn(events, type);
}

function decodeFrame(value: unknown): ServerFrame | null {
  if (!value || typeof value !== "object" || !("type" in value)) return null;
  const { type } = value;
  switch (type) {
    case "hello": {
      if (!("protocol" in value) || typeof value.protocol !== "number") return null;
      if (!("build" in value) || typeof value.build !== "string") return null;
      const ops = "ops" in value ? value.ops : [];
      if (!Array.isArray(ops) || !ops.every((op) => typeof op === "string")) return null;
      return { type, protocol: value.protocol, build: value.build, ops };
    }
    case "reply":
    case "failure": {
      if (!("id" in value) || typeof value.id !== "number") return null;
      const { id } = value;
      if (type === "reply" && "data" in value) return { type, id, data: value.data };
      if (type === "failure" && "error" in value && typeof value.error === "string") {
        return { type, id, error: value.error };
      }
      return { type: "failure", id, error: "Invalid dashboard reply." };
    }
    case "event":
      return isEventFrame(value) ? value : null;
    case "resync":
      return "reason" in value && typeof value.reason === "string"
        ? { type, reason: value.reason }
        : null;
    case "unavailable":
    case "unpaired":
      return "error" in value && typeof value.error === "string"
        ? { type, error: value.error }
        : null;
    default:
      return null;
  }
}

function isEventFrame(frame: object): frame is FrameOf<"event"> {
  if (!("event" in frame) || !frame.event || typeof frame.event !== "object") return false;
  if (
    !("type" in frame.event) ||
    !eventType(frame.event.type) ||
    !events[frame.event.type](frame.event)
  )
    return false;
  if ("report" in frame && typeof frame.report !== "string") return false;
  if ("cursor" in frame) {
    const { cursor } = frame;
    if (!cursor || typeof cursor !== "object") return false;
    if (!("sequence" in cursor) || typeof cursor.sequence !== "number") return false;
    if ("generation" in cursor && typeof cursor.generation !== "string") return false;
  }
  return true;
}

function receive(payload: string) {
  let frame: ServerFrame | null;
  try {
    frame = decodeFrame(JSON.parse(payload));
  } catch {
    return;
  }
  if (!frame) return;
  record("in", frame);
  if (frame.type === "reply" || frame.type === "failure") {
    const waiter = pending.get(frame.id);
    if (!waiter) return;
    pending.delete(frame.id);
    if (frame.type === "reply") waiter.resolve(frame.data);
    else waiter.reject(new Error(frame.error));
    return;
  }
  if (frame.type === "hello") {
    setLink({ hello: { protocol: frame.protocol, build: frame.build, ops: frame.ops } });
    ready();
  }
  if (frame.type === "unavailable") setLink({ status: "unavailable", error: frame.error });
  if (frame.type === "unpaired") {
    forgetToken();
    setLink({ status: "unpaired", error: frame.error });
  }
  for (const listener of listeners) listener(frame);
}

function schedule() {
  clearTimeout(retryTimer);
  setLink({ status: "offline", retryAt: Date.now() + delay });
  retryTimer = window.setTimeout(connect, delay);
  delay = Math.min(delay * 2, BACKOFF_MAX_MS);
}

export function connect(): void {
  if (
    socket &&
    (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING)
  )
    return;
  clearTimeout(retryTimer);
  const token = pairingToken();
  if (!token) {
    setLink({ status: "unpaired", retryAt: 0 });
    return;
  }
  const url = new URL("api/ws", location.href);
  url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  url.hash = "";
  url.search = "";
  const current = new WebSocket(url);
  socket = current;
  const unavailable = store.get().link.status === "unavailable";
  setLink({ status: unavailable ? "unavailable" : "connecting", retryAt: 0 });
  current.addEventListener("open", () => {
    if (socket !== current) return;
    current.send(JSON.stringify({ op: "pair", token }));
    setLink({ status: "open", everOpen: true, error: null, hello: null });
  });
  current.addEventListener("message", (event: MessageEvent<string>) => receive(event.data));
  current.addEventListener("close", () => {
    if (socket !== current) return;
    socket = null;
    for (const { reject } of pending.values()) reject(new Error("The connection dropped."));
    pending.clear();
    const { status } = store.get().link;
    if (status === "unpaired") return;
    schedule();
    if (status === "unavailable") setLink({ status: "unavailable" });
  });
}

export function reconnect(): void {
  delay = BACKOFF_START_MS;
  connect();
}

function repair() {
  const old = socket;
  socket = null;
  old?.close();
  for (const { reject } of pending.values()) reject(new Error("The connection dropped."));
  pending.clear();
  setLink({ status: "connecting", error: null });
  reconnect();
}

export function pair(token: string): boolean {
  if (!adoptToken(token)) return false;
  repair();
  return true;
}

export function linkServed(): void {
  delay = BACKOFF_START_MS;
}

export function request(op: string, fields: Record<string, unknown> = {}): Promise<unknown> {
  const open = socket;
  if (!open || open.readyState !== WebSocket.OPEN) return Promise.reject(new Error("Offline."));
  const id = nextId;
  nextId += 1;
  const frame = { id, op, ...fields };
  const { promise, resolve, reject } = Promise.withResolvers<unknown>();
  pending.set(id, { resolve, reject });
  record("out", frame);
  open.send(JSON.stringify(frame));
  return promise;
}

export function run(command: { type: string; [field: string]: unknown }): Promise<unknown> {
  return request("run", { command });
}

export function onFrame<T extends FrameType>(
  type: T,
  listener: (frame: FrameOf<T>) => void,
): () => void {
  const isType = (frame: ServerFrame): frame is FrameOf<T> => frame.type === type;
  const hear = (frame: ServerFrame) => {
    if (isType(frame)) listener(frame);
  };
  listeners.add(hear);
  return () => listeners.delete(hear);
}

export function onReady(listener: () => void): () => void {
  readyListeners.add(listener);
  return () => readyListeners.delete(listener);
}

export function linkOpen(): boolean {
  return socket?.readyState === WebSocket.OPEN;
}

export function supports(op: string): boolean {
  return store.get().link.hello?.ops.includes(op) ?? false;
}

function wake() {
  if (document.visibilityState === "visible" && !socket) reconnect();
}

document.addEventListener("visibilitychange", wake);
window.addEventListener("pageshow", wake);
window.addEventListener("online", wake);
window.addEventListener("hashchange", () => {
  if (takeFromAddress()) repair();
});
