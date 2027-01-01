import type { LoopEnd, LoopEvidence, LoopPhase, LoopStatus } from "./types.ts";

export type LoopLine = { lead: string; parts: string[]; paused: boolean };

export function loopIsOn(phase: LoopPhase | undefined): boolean {
  return (
    phase?.state === "armed" ||
    phase?.state === "turn" ||
    phase?.state === "judging" ||
    phase?.state === "paused"
  );
}

export function loopCountsDown(status: LoopStatus | null): boolean {
  return (
    status !== null &&
    loopIsOn(status.phase) &&
    status.limit?.kind === "duration" &&
    status.deadlineMs !== undefined
  );
}

const LEADS: Record<string, string> = {
  armed: "Loop: your next prompt repeats",
  turn: "Loop running",
  judging: "Loop checking",
  paused: "Loop paused",
};

export function timeLeft(leftMs: number): string {
  const total = Math.ceil(Math.max(0, leftMs) / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) return minutes > 0 ? `${hours}h${minutes}m left` : `${hours}h left`;
  if (minutes > 0) return seconds > 0 ? `${minutes}m${seconds}s left` : `${minutes}m left`;
  return `${seconds}s left`;
}

export function evidenceText(evidence: LoopEvidence): string {
  switch (evidence.kind) {
    case "exited":
      return `exit ${evidence.code}`;
    case "no_status":
      return "no exit status";
    case "timed_out":
      return "timed out";
    case "spawn_failed":
      return "could not run";
    case "cancelled":
      return "cancelled";
    case "ruled":
      return evidence.met ? "judged met" : "judged not met";
    case "unruled":
      return "judge could not decide";
    default:
      return "unknown";
  }
}

const VERDICTS = ["condition met", "not met yet", "check broken", "no answer"];

function conditionText(status: LoopStatus): string | null {
  const condition = status.condition;
  if (!condition) return null;
  const command = condition.command
    .split(/[\s\p{Cc}]+/u)
    .filter(Boolean)
    .join(" ");
  const label = condition.until ? "until" : "while";
  return `${condition.stated ? `${label} (judged)` : label} ${command}`;
}

function limitText(status: LoopStatus, now: number): string | null {
  const limit = status.limit;
  if (!limit) return null;
  if (limit.kind === "iterations") {
    return status.remaining === undefined
      ? null
      : `${status.remaining} of ${limit.iterations} left`;
  }
  return status.deadlineMs === undefined ? null : timeLeft(status.deadlineMs - now);
}

export function loopLine(status: LoopStatus | null, now: number): LoopLine | null {
  if (!status || !loopIsOn(status.phase)) return null;
  const parts: string[] = [];
  if (status.iteration > 0) parts.push(`iteration ${status.iteration}`);
  const limit = limitText(status, now);
  if (limit) parts.push(limit);
  const condition = conditionText(status);
  if (condition) parts.push(condition);
  const check = status.lastCheck;
  if (check) {
    const verdict = status.verdict === undefined ? undefined : VERDICTS[status.verdict];
    parts.push(
      `last check after iteration ${check.iteration}: ${evidenceText(check.evidence)}${verdict ? `, ${verdict}` : ""}`,
    );
  }
  return {
    lead: LEADS[status.phase.state] ?? "Loop",
    parts,
    paused: status.phase.state === "paused",
  };
}

export function endReason(end: LoopEnd, status: LoopStatus): string {
  switch (end) {
    case "satisfied": {
      const holds =
        status.condition && !status.condition.until
          ? "its condition no longer holds"
          : "its condition holds";
      return status.condition?.stated ? `a model judge found ${holds}` : holds;
    }
    case "check_broke": {
      const check = status.lastCheck;
      return check
        ? `the condition check broke (${evidenceText(check.evidence)})`
        : "the condition check broke";
    }
    case "out_of_turns":
      return "its iterations are used up";
    case "out_of_time":
      return "its time is up";
    case "turns_failed":
      return `${status.failures} turns failed in a row`;
    case "out_of_budget":
      return "the budget funds no further turn";
    case "stopped":
      return "you stopped it";
    default:
      return end;
  }
}

export function loopEndNote(status: LoopStatus): { kind: string; text: string } | null {
  if (status.phase.state !== "ended") return null;
  const { end } = status.phase;
  const after = status.iteration > 0 ? ` after iteration ${status.iteration}` : "";
  return {
    kind: end === "check_broke" || end === "turns_failed" ? "error" : "note",
    text: `Loop ended${after}: ${endReason(end, status)}.`,
  };
}
