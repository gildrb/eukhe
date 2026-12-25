
type JsonValue = string | number | boolean | null | JsonValue[] | JsonObject;

type JsonObject = { [key: string]: JsonValue };

type SessionExportData = {
  header: SessionHeader;
  entries: SessionEntry[];
  leafId: string | null;
  systemPrompt?: string;
  tools?: ExportTool[];
};

type SessionHeader = {
  type: "session";
  version?: number;
  id: string;
  timestamp: string;
  cwd: string;
  parentSession?: string;
  rlmDepth?: number;
  git?: GitContext;
};

type GitContext = { repoUrl?: string; commit?: string; branch?: string };

type EntryBase = {
  id: string;
  parentId: string | null;
  timestamp: string | null;
};

type MessageEntry = EntryBase & { type: "message"; message: AgentMessage };

type ThinkingLevelChangeEntry = EntryBase & { type: "thinking_level_change"; thinkingLevel: string };

type ServiceTierChangeEntry = EntryBase & { type: "service_tier_change"; serviceTier: ServiceTier | null };

type ServiceTier = "auto" | "default" | "flex" | "scale" | "priority";

type ModelChangeEntry = EntryBase & { type: "model_change"; provider: string; modelId: string };

type CompactionEntry = EntryBase & {
  type: "compaction";
  summary: string;
  firstKeptEntryId: string;
  tokensBefore: number;
  details?: JsonValue;
  fromHook?: boolean;
  customInstructions?: string;
  usage?: Usage;
};

type BranchSummaryEntry = EntryBase & {
  type: "branch_summary";
  fromId: string;
  summary: string;
  details?: JsonValue;
  fromHook?: boolean;
  usage?: Usage;
};

type CustomEntry = EntryBase & { type: "custom"; customType: string; data?: JsonValue };

type ChildUsageAttributedEntry = EntryBase & {
  type: "child_usage_attributed";
  targetId: string;
  childUsage: Usage;
  aggregateUsage: Usage;
  origin?: "spawn_task" | "agent_message" | "direct_user";
};

type LabelEntry = EntryBase & { type: "label"; targetId: string; label?: string };

type SessionInfoEntry = EntryBase & { type: "session_info"; name?: string };

type SessionStateEntry = EntryBase & {
  type: "session_state";
  state: { status: "active" | "archived" | "crash" };
};

type GitStateEntry = EntryBase & { type: "git_state"; git: GitContext };

type CustomMessageEntry = EntryBase & {
  type: "custom_message";
  customType: string;
  content: UserContent | null;
  details?: JsonValue;
  display: boolean;
};

type SessionEntry =
  | MessageEntry
  | ThinkingLevelChangeEntry
  | ServiceTierChangeEntry
  | ModelChangeEntry
  | CompactionEntry
  | BranchSummaryEntry
  | CustomEntry
  | ChildUsageAttributedEntry
  | LabelEntry
  | SessionInfoEntry
  | SessionStateEntry
  | GitStateEntry
  | CustomMessageEntry;

type AgentMessage =
  | UserMessage
  | AssistantMessage
  | ToolResultMessage
  | BashExecutionMessage
  | CustomMessage
  | BranchSummaryMessage
  | CompactionSummaryMessage;

type UserMessage = {
  role: "user";
  content: UserContent;
  timestamp: number;
};

type AssistantMessage = {
  role: "assistant";
  content: AssistantContentBlock[];
  api: string;
  provider: string;
  model: string;
  responseModel?: string;
  responseId?: string;
  providerThinkingLevel?: string;
  thinkingLevel?: string;
  diagnostics?: JsonObject[];
  usage: Usage;
  stopReason: StopReason;
  deferred?: JsonObject;
  errorMessage?: string;
  rawStopReason?: string;
  stopReasonRaw?: string;
  endTurn?: boolean;
  timestamp: number;
  durationMs?: number;
  timing?: JsonObject;
};

type StopReason = "pending" | "stop" | "length" | "toolUse" | "error" | "aborted" | "deferred";

type ToolResultMessage = {
  role: "toolResult";
  toolCallId: string;
  toolName?: string;
  content: UserContentBlock[];
  details?: ToolResultDetails | null;
  usage?: Usage;
  nestedCalls?: JsonObject;
  isError: boolean;
  timestamp: number;
  durationMs?: number;
};

type ToolResultDetails = { diff?: string };

type BashExecutionMessage = {
  role: "bashExecution";
  content?: never;
  command: string;
  output: string;
  exitCode?: number;
  cancelled: boolean;
  omitted?: JsonObject;
  artifact?: string;
  timestamp: number;
  excludeFromContext?: boolean;
};

type CustomMessage = {
  role: "custom";
  customType: string;
  content: UserContent;
  display: boolean;
  details?: JsonValue;
  timestamp: number;
};

type BranchSummaryMessage = {
  role: "branchSummary";
  content?: never;
  summary: string;
  fromId: string;
  timestamp: number;
};

type CompactionSummaryMessage = {
  role: "compactionSummary";
  content?: never;
  summary: string;
  tokensBefore: number;
  retainedMessageCount?: number;
  customInstructions?: string;
  timestamp: number;
};

type UserContent = string | UserContentBlock[];

type UserContentBlock = TextContent | ImageContent;

type AssistantContentBlock = TextContent | ThinkingContent | ToolCall;

type TextContent = {
  type: "text";
  text: string;
  textSignature?: string;
  cacheBreakpoint?: "ephemeral";
};

type ThinkingContent = {
  type: "thinking";
  thinking: string;
  thinkingSignature?: string;
  redacted?: boolean;
};

type ImageContent = {
  type: "image";
  data: string;
  mimeType: string;
};

type ToolCall = {
  type: "toolCall";
  id: string;
  name: string;
  arguments: JsonObject;
  thoughtSignature?: string;
  namespace?: string;
};

type Usage = {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  cacheWrite1h?: number;
  reasoning?: number;
  totalTokens: number;
  cost: UsageCost;
};

type UsageCost = { input: number; output: number; cacheRead: number; cacheWrite: number; total: number };

type ExportTool = { readonly name: string; readonly description: string; readonly parameters: ToolParametersSchema };

type ToolParametersSchema = JsonObject &
  (
    | { readonly properties: { readonly [name: string]: ToolParameterSchema }; readonly required?: string[] }
    | { readonly properties?: undefined; readonly required?: string[] }
  );

type ToolParameterSchema = JsonObject & {
  type?: string | string[];
  description?: string;
};
