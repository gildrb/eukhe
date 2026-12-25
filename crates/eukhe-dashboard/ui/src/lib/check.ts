import type { CheckProgress } from "./types.ts";

export type RunningCheck = { check: CheckProgress; at: number };

export function checkKey(check: CheckProgress): string {
  return `${check.child}:${check.place}`;
}

export function elapsedText(ms: number): string {
  const total = Math.floor(Math.max(0, ms) / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) return `${hours}h ${minutes}m ${seconds}s`;
  if (minutes > 0) return `${minutes}m ${seconds}s`;
  return `${seconds}s`;
}

export function checkLine({ check, at }: RunningCheck, now: number): string {
  const place =
    check.place === "checkout" ? `${check.child}'s checkout` : `after ${check.child}'s integration`;
  const elapsed = elapsedText(check.elapsedMs + Math.max(0, now - at));
  const head = `check running ${elapsed}: ${check.command} (${place})`;
  const last = check.phase.kind === "running" ? check.phase.lastLine : null;
  return last ? `${head}; last line: ${last}` : head;
}
