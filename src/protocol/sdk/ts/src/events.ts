import type { PlanEntry, SessionUpdate, StopReason, ToolCallContent, ToolKind } from "@agentclientprotocol/sdk";

import type { RunReport } from "./extensions.ts";

export type EukheEvent =
  | { $: "Text"; text: string }
  | { $: "Thinking"; text: string }
  | { $: "ToolCallStart"; id: string; title: string; kind: ToolKind | null; input: unknown }
  | {
      $: "ToolCallUpdate";
      id: string;
      title: string | null;
      content: readonly ToolCallContent[] | null;
      output: unknown;
    }
  | {
      $: "ToolCallEnd";
      id: string;
      outcome: "completed" | "failed";
      content: readonly ToolCallContent[] | null;
      output: unknown;
    }
  | { $: "Plan"; entries: readonly PlanEntry[] }
  | { $: "RunReport"; report: RunReport }
  | { $: "TurnEnd"; stopReason: StopReason };

export function eventsOfUpdate(update: SessionUpdate): readonly EukheEvent[] {
  switch (update.sessionUpdate) {
    case "agent_message_chunk":
      return update.content.type === "text" ? [{ $: "Text", text: update.content.text }] : [];
    case "agent_thought_chunk":
      return update.content.type === "text" ? [{ $: "Thinking", text: update.content.text }] : [];
    case "tool_call":
      return [
        {
          $: "ToolCallStart",
          id: update.toolCallId,
          title: update.title,
          kind: update.kind ?? null,
          input: update.rawInput,
        },
      ];
    case "tool_call_update":
      return [toolCallProgress(update)];
    case "plan":
      return [{ $: "Plan", entries: update.entries }];
    case "user_message_chunk":
    case "plan_update":
    case "plan_removed":
    case "available_commands_update":
    case "current_mode_update":
    case "config_option_update":
    case "session_info_update":
    case "usage_update":
    case "notice":
    case "compaction_update":
    case "compaction_summary_chunk":
    case "subagent_update":
    case "session_message":
    case "session_message_chunk":
      return [];
    default: {
      const _: never = update;
      return _;
    }
  }
}

function toolCallProgress(update: Extract<SessionUpdate, { sessionUpdate: "tool_call_update" }>): EukheEvent {
  const content = update.content ?? null;
  switch (update.status) {
    case "completed":
    case "failed":
      return { $: "ToolCallEnd", id: update.toolCallId, outcome: update.status, content, output: update.rawOutput };
    case "pending":
    case "in_progress":
    case null:
    case undefined:
      return {
        $: "ToolCallUpdate",
        id: update.toolCallId,
        title: update.title ?? null,
        content,
        output: update.rawOutput,
      };
    default: {
      const _: never = update.status;
      return _;
    }
  }
}
