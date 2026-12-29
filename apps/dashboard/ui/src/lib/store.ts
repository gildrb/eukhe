import { useSyncExternalStore } from "react";
import type { Session } from "./turn.ts";
import type { SessionRow } from "./types.ts";

export type Theme = "system" | "light" | "dark";
export type Lane = "steer" | "followUp";

export type Prefs = { theme: Theme; enterSendsOnTouch: boolean; notify: boolean; lane: Lane };

export type LinkStatus = "connecting" | "open" | "offline" | "unavailable" | "unpaired";

export type Frame = {
  seq: number;
  at: number;
  dir: "in" | "out";
  type: string;
  data: Record<string, unknown>;
};

export type State = {
  link: {
    status: LinkStatus;
    everOpen: boolean;
    catchingUp: boolean;
    retryAt: number;
    error: string | null;
    hello: { protocol: number; build: string; ops: string[] } | null;
  };
  sessions: { rows: SessionRow[]; loaded: boolean; loading: boolean; error: string | null };
  session: Session | null;
  opening: { id: string | null; error: string | null } | null;
  prefs: Prefs;
  frames: Frame[];
  framesSeq: number;
  tick: number;
  notice: string | null;
};

export const PREFS_KEY = "eukhe.prefs";

function decodePrefs(saved: unknown, prefs: Prefs): Prefs {
  if (!saved || typeof saved !== "object") return prefs;
  if ("enterSendsOnTouch" in saved && typeof saved.enterSendsOnTouch === "boolean") {
    prefs.enterSendsOnTouch = saved.enterSendsOnTouch;
  }
  if ("notify" in saved && typeof saved.notify === "boolean") prefs.notify = saved.notify;
  if ("lane" in saved && (saved.lane === "steer" || saved.lane === "followUp")) {
    prefs.lane = saved.lane;
  }
  return prefs;
}

function storedPrefs(): Prefs {
  const defaults: Prefs = {
    theme: "system",
    enterSendsOnTouch: false,
    notify: false,
    lane: "steer",
  };
  try {
    const theme = localStorage.getItem("theme");
    if (theme === "dark" || theme === "light") defaults.theme = theme;
    const saved = localStorage.getItem(PREFS_KEY);
    return saved === null ? defaults : decodePrefs(JSON.parse(saved), defaults);
  } catch {
    return defaults;
  }
}

let state: State = {
  link: {
    status: "connecting",
    everOpen: false,
    catchingUp: false,
    retryAt: 0,
    error: null,
    hello: null,
  },
  sessions: { rows: [], loaded: false, loading: false, error: null },
  session: null,
  opening: null,
  prefs: storedPrefs(),
  frames: [],
  framesSeq: 0,
  tick: 0,
  notice: null,
};

const listeners = new Set<() => void>();
let scheduled = false;

function flush() {
  scheduled = false;
  for (const listener of listeners) listener();
}

export const store = {
  get(): State {
    return state;
  },
  set(patch: Partial<State> | ((current: State) => Partial<State> | null)): void {
    const next = typeof patch === "function" ? patch(state) : patch;
    if (!next) return;
    state = { ...state, ...next };
    if (scheduled) return;
    scheduled = true;
    if (document.hidden) queueMicrotask(flush);
    else requestAnimationFrame(flush);
  },
  subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
};

export function useStore<T>(select: (current: State) => T): T {
  return useSyncExternalStore(
    (listener) => store.subscribe(listener),
    () => select(state),
  );
}
