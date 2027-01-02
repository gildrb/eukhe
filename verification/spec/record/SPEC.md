# record (spec): the complete replayable record

Status: spec-only pillar; not built as specified. Last reconciled against the current tree on 2027-01-02. Existing pieces are listed in section 3; per-requirement coverage is in section 10. None of the proposed law names in section 4 exists yet.

Ids `T1..T12` are provisional: `T1..T16` already name the landed agent-tree requirements in `verification/spec/README.md` (and `verification/spec/PILLARS.md`), so the record pillar must take fresh letters before it lands.

Every decision and every effect of every agent is written down with who
caused it. The record shows when it was changed. A session can be replayed
from it to the same decisions, with no effect. One query audits a whole tree
of agents. The pillar builds on the commit log, the session tree's journal,
the tool-call gate (intent before effect), the versioned tool calls and the
input origins; it adds what is missing: decisions as entries, causes, a hash
chain with anchors, the replay, and the audit across agents.

## 1. Words

- **record**: per session, one ordered list of entries, append only. It is
  the session's commit log seen as evidence, not a second store.
- **entry kinds**: an **input** is a fact from outside the harness (a user's
  words, a model's reply, a tool's output, a client's answer, a clock
  reading, a file's content digest, a setting's value). A **decision** is one
  call of a rule of the compiled core: which rule, which inputs, the answer.
  An **effect** is something done to the world: its intent, then its outcome.
- **author**: the principal an entry is attributed to: a user (through which
  client), an agent, the harness itself (a timer, a restart).
- **cause**: the earlier entries an entry was made from. An **origin** is an
  entry with no cause: only a user's input, a schedule firing, or the
  harness's own start; nothing else may be one.
- **head**: the pair (length, digest) that stands for a whole record.
  **anchor**: a head of one record stored where its writer cannot rewrite it
  (the parent's record, the daemon's ledger). **anchor point**: when a head
  is anchored: a spawn, a report, the end of a turn, a close.
- **verify**: check a record against its own links and its anchors.
  **replay**: rebuild each decision's request from the inputs it names, ask
  the core again, compare with the recorded answer.
- **divergence**: the first entry where a replayed decision differs.

## 2. Requirements

|Id|Requirement|
|---|---|
|T1|Complete. Every decision of the session engine and every effect appears in the record: a model request, a tool run, a file write, a program run, a message sent or delivered, a spawn, a refusal, an editor's permission request and its answer (I12), a grant or a revoke, a settings change, a compaction. An effect's intent is acknowledged in the record before the effect starts; it never has two outcomes, and has exactly one once the session is open again after any crash.|
|T2|Attributed. Every entry names its author and its cause. Only a user's input, a schedule firing or the harness's start has no cause. Following causes from any entry reaches such an origin in finitely many steps: no effect without a user, a schedule or a parent behind it; no cycle.|
|T3|Ordered. Entries of one session have one order. Across sessions, a spawn precedes the child's first entry, a send precedes its delivery, a report precedes its placement. Time of day is an input like any other: no decision reads a clock that the record does not hold.|
|T4|Tamper-evident. Each entry is bound by a hash to all entries before it. Short of a collision of that hash, a record that differs in any entry (changed, removed, inserted, moved) from the one a head or an anchor was taken from fails verification against it, and a record cut short fails against any anchor taken after the cut. Verification names the first entry whose link or anchor does not hold. What was appended after the last anchor is evident only from the next anchor on.|
|T5|Crash-clean. After a crash at any point, what an open reads verifies, and holds every acknowledged entry. An anchor is taken only of acknowledged entries, so the unacknowledged tail that an open cuts is never reported as tampering.|
|T6|Replayable. Replaying a record gives every decision the answer the record holds, byte for byte, on the same core. A replay causes no effect and appends nothing. When a decision differs (another core, a changed record), the replay reports the first divergence: its place, the recorded answer, the new one.|
|T7|Inputs complete. Everything a decision read is in the record before the decision: no decision depends on a value the record lacks. A replay that misses an input says which and whether it was removed or redacted, and decides nothing in its place.|
|T8|The whole tree. A child's head is anchored in its parent's record at spawn and at each report, and a root's head in the daemon's ledger at each of its anchor points. Verifying a root verifies every record of its tree against its last anchor; a missing child record is reported as missing, a deleted one as deleted.|
|T9|Audit. One query over a tree answers: for an effect (a write to a path, a program run, a send to a host), which agent did it, by which decision, from which origin; and for an agent, every effect it caused. The answer is exactly the matching effect entries, each once, each with its agent, its decision and its origin, in an order that respects T3.|
|T10|No credential, and redaction keeps the proof. No credential value is in the record. An entry's content can be redacted to its digest: the content is gone, the record still verifies, every other entry is untouched, and a replay that needs it says it is redacted. Deleting a session writes a tombstone in its parent's record and in the ledger.|
|T11|Out of an agent's reach. A write or a delete by an agent that targets a record, an anchor or the ledger is refused, whatever the agent holds (`verification/spec/security/SPEC.md` C11: they are part of the store). Reading another agent's record is a read like any other.|
|T12|Portable. An exported record verifies and replays with the released verifier alone, to the verdicts its source gives: no daemon, no network, no access to the machine it came from. Its format is versioned under `verification/spec/contract/SPEC.md` W9.|

## 3. What exists in eukhe

### Current tree

|Area|What it gives today|Where|
|---|---|---|
|commit log|`main.jsonl` is an append-only commit log of one JSON commit marker per line plus sidecar files for documents and tasks; `JsonlStorage` flushes when `fsync` is on, acknowledges a commit only after its marker is durable, replays committed records on open, and truncates a torn tail. The compiled `Entry::Log` plans flush, append and ack steps. D1 proves acknowledgment survival, complete-line reads and commit-prefix order.|`src/engine/storage/src/storage/jsonl/storage.rs`, `src/engine/storage/src/storage/jsonl/replay.rs`, `src/engine/storage/src/storage/jsonl/plan.rs`, `verification/spec/durable/log.bend`, `verification/laws/log.bend` (`log_ack_durable`, `log_reads_lines`, `log_only_commits`)|
|session tree|One tree holds a session's state; `TreeHistory`/`StateTree::from_history` and the compiled `Entry::Tree` journal replay records into the tree, `snapshot_at` returns a prefix snapshot, and `rewind_plan` derives a rewind; laws prove replay soundness and snapshot catch-up.|`src/engine/storage/src/tree/journal.rs`, `src/engine/storage/src/tree/state.rs`, `verification/spec/durable/tree.bend`, `verification/laws/tree.bend` (`tree_replay_sound`, `tree_replay_spec`, `tree_snapshot_catches_up`)|
|intent before effect|A tool runs only for a call of a committed assistant entry; the compiled tool-call gate and `once` rules decide safe/unsafe recovery across restarts; each call settles once and an unsafe call never runs twice across a restart. H1 proves the gate and effect-once model; the once/effects requirements O1-O8 in `verification/spec/README.md` model the effect life journal, while Rust enforces tool recovery and records unknown effects.|`verification/spec/harness/effect.bend`, `verification/laws/tool_call.bend` (`execute_after_committed`, `effect_once`, `stream_settles_once`), `verification/spec/once/life.bend`, `verification/laws/once.bend`, `src/engine/storage/src/harness/tool.rs`|
|effects ledger|The session's `eukhe.effects` document records irreversible effects that ran (id `e1`, `e2`, …, command, classes, agent, run; recording the same key changes nothing) and steps cut by a crash (`unknown`), so the end-of-run report and `/effects` read one durable ledger.|`src/engine/storage/src/harness/effects.rs`, `src/engine/src/execution/ran_effects.rs`, `src/protocol/types/src/effects.rs`, `verification/laws/irreversible.bend`, `src/apps/cli/src/daemon_command.rs`|
|versioned calls|Every stored tool call carries `family@rev`; older calls are lifted along family steps to the current rev, keeping unmapped arguments and recording rename/fill/clash receipts. Laws prove reach-current, op order, idempotence and entry exactness; Rust applies the lift when reading messages and writes the receipt into tool-result details.|`verification/spec/harness/lift.bend`, `verification/laws/call_lift.bend` (`call_lift_reaches_current`, `call_lift_ops_in_order`, `call_lift_idempotent`), `src/engine/storage/src/harness/lift.rs`, `src/engine/storage/src/harness/context.rs`|
|argument repairs|Each repair of a call's arguments (rename, alias, scalar coercion) is carried in the repaired invocation and recorded once; the compiled arg-repair entry is pure and idempotent, and refuses unknown, ambiguous or aliased keys. Tool results expose repairs as diagnostics.|`verification/spec/harness/arguments.bend`, `verification/laws/arg_repair.bend`, `verification/laws/arg_repair/coerce.bend`, `src/engine/storage/src/harness/tool/arguments.rs`, `src/engine/storage/src/harness/tool.rs`|
|entries|An entry record has `id`, `kind`, `conversationId`, optional `head`, `byTaskId`, message/data/edits; user-role entries carry `InputOrigin` (user, loop, autonomous, director, quota resume, compaction resume, restart resume, report; goal retained for old sessions).|`src/engine/storage/src/types/transcript.rs`, `src/engine/src/storage/entries.rs`, `src/protocol/types/src/input_origin.rs`, `src/protocol/types/src/session.rs`|
|usage|A child's usage is attributed into its parent with the row that spawned it: the registry writes `ChildUsageAttributionEntry` deltas against the spawning assistant entry.|`src/engine/src/orchestration/children/registry.rs`, `src/protocol/types/src/session.rs`, `src/engine/src/orchestration/children/tests.rs`|
|observation ledger|A per-session `semantic-edges.jsonl` records session registration (parent session and spawn request id), model request start/end/fail, compaction begin/end and child returns; opening ignores a torn final line and appending repairs it; no chain or anchor is stored.|`src/engine/src/session/observe/semantic_edges.rs`, `src/engine/src/session/observe/semantic_edges/ledger.rs`|
|replays in small|The codemode sandbox replays its journal deterministically after a kill without rerunning finished calls; the autoresearch store rebuilds its state from its log and validates journal prefix/offset.|`src/engine/storage/src/codemode/sandbox/mod.rs`, `src/engine/storage/src/codemode/tests/replay.rs`, `src/engine/src/execution/autoresearch/store.rs`|
|session export and import|`eukhe session export` writes an HTML file carrying session metadata (version `CURRENT_SESSION_VERSION` = 3) and message/custom/compaction rows; legacy JSONL sessions import into durable storage via staging. This is a session view, not a record export with a verifier.|`src/engine/src/storage/export.rs`, `src/engine/src/storage/export_html/mod.rs`, `src/engine/src/storage/import.rs`, `src/apps/cli/src/session_export.rs`, `src/engine/src/storage/history/mod.rs`|
|pure decisions|The compiled Bend core exposes one byte-in/byte-out entry per area keyed by fixed ids (never reused or changed); a rule call is deterministic on its request bytes, which is what a replay needs once request bytes are kept.|`verification/bend/core_entries.txt`, `verification/bridge/WIRE.md`, `verification/bridge/src/lib.rs`|

Gaps against the requirements:

1. Decisions are not entries. Compiled-core calls (`verification/bridge/src/lib.rs`, `verification/bridge/src/entries.rs`) write no request/answer entries; only their outcomes appear in transcript entries or specialized journals (session tree, codemode, effect ledger) (T1, T6).
2. Model requests are not recorded: Rust rebuilds each request from the transcript and settings through prompt assembly, quirks and the privacy scrubber (`src/engine/storage/src/harness/generation.rs`, `src/engine/src/session/prompts/system_prompt.rs`, `src/integrations/ai/src/quirks/`, `src/engine/src/session/models/provider.rs`), without storing the bytes sent or a digest of them (T7).
3. Settings and effects are only partly recorded. Agent settings changes live in `eukhe.cvar.agent` (`src/engine/src/session/cvar_agent.rs`) and `pi.agent` (`src/engine/storage/src/harness/agent.rs`), while user edits of settings files loaded in `src/engine/src/session/settings.rs` are not appended as entries (T1). The irreversible effects that ran are in the per-root `eukhe.effects` document (`src/engine/storage/src/harness/effects.rs`, `src/engine/src/execution/ran_effects.rs`); reversible effects are not recorded as effects: only their tool results (and prompt-level workspace snapshots for undo) remain (T1).
4. No integrity beyond torn-tail repair: a valid altered line in `main.jsonl` or `semantic-edges.jsonl` still reads; neither file has a digest, chain, head or anchor (`src/engine/storage/src/storage/jsonl/replay.rs`, `src/engine/storage/src/storage/jsonl/storage.rs`, `src/engine/src/session/observe/semantic_edges/ledger.rs`) (T4, T5, T8).
5. Causes and cross-session links are partial: entries carry `byTaskId`, `ConversationRecord` records parent/owner (`src/engine/storage/src/types/transcript.rs`), user inputs carry `InputOrigin` (`src/protocol/types/src/input_origin.rs`), and `semantic-edges.jsonl` records parent/spawn request and child returns (`src/engine/src/session/observe/semantic_edges.rs`); no entry names the decision that allowed it, causes are not entry references, and a child's first entry is not bound by digest to the parent's spawn entry (T2, T3, T8).
6. No audit across sessions beyond the per-root irreversible-effects ledger: `/effects` and `eukhe effects [<agent>]` read one session's `eukhe.effects` document (`src/apps/cli/src/daemon_command.rs`, `src/apps/tui/src/interaction/session_ui/effects.rs`, `src/protocol/types/src/effects.rs`), which names the agent and run but no decision or origin and has no tree-wide merged order; session storage is read one directory at a time (T9).
7. Clock readings, generated ids, file digests and full request bytes that decisions read are not captured as inputs; timestamps and ids are minted at runtime (`src/engine/src/execution/ran_effects.rs`, `src/engine/src/session/observe/semantic_edges.rs`, `src/engine/src/session/prompts/system_prompt.rs`), and workspace snapshot digests (`src/engine/src/storage/workspace_snapshot/mod.rs`) do not feed a decision record (T7).
8. No redaction, credential-value filter on stored entries or record-level delete tombstone: entry content is stored raw, and session deletion via `src/runtime/daemon/src/workspace/saved_session_commands.rs` removes or trashes storage without writing a tombstone in a parent's record or a ledger; redaction to digest does not exist (T10).
9. Write protection is partial: own-path rules refuse writes to session records and `sessions-archive` through Eukhe's tools (`src/engine/src/execution/path_policy.rs`, `verification/laws/path_own.bend`), but there are no separate anchors or ledger to protect and programs are unconfined, so an agent's program can still reach these files (T11).
10. Portable record export does not exist: session HTML export and legacy import (`src/engine/src/storage/export.rs`, `src/engine/src/storage/import.rs`, `src/apps/cli/src/session_export.rs`) carry a versioned session view, but there is no record export, standalone verifier or replay with no daemon or network (T12).

## 4. Proposed laws (requirement laws only)

|Req|Law|States|Rejects|
|---|---|---|---|
|T1|`record_intent_before_effect`|In the world of one effect (commits, runs, crashes, aborts), an effect starts only after its intent entry is acknowledged; this extends `execute_after_committed` from tool calls to every effect kind.|A message sent, then logged.|
|T1|`record_outcome_once`|In every state a started effect has at most one outcome entry; after the next completed open it has exactly one (an effect a crash cut is settled as interrupted).|Two results after a retry; none after a restart.|
|T1|`record_decision_is_call`|The answer a decision entry holds is the rule's answer on the request it holds, and the host model acts only on an answer it recorded.|A decision logged after a fallback changed it.|
|T2|`attr_entry_needs_author_and_cause`|An append without an author, or with a cause that names no earlier entry, is refused and changes nothing.|Entries with a dangling cause accepted.|
|T2|`attr_origin_only_user_or_schedule`|An entry with no cause is accepted only when its author is a user or the harness's schedule or start.|A model reply or a tool output recorded as a causeless input, so the effects after it have no one behind them.|
|T2|`attr_reaches_origin`|From every entry of a verified tree, following causes ends at an origin within as many steps as the entry's place in the tree's merged order.|A cause that points forward, or at itself.|
|T3|`order_links_respected`|In the merged order of a tree's records, each record keeps its own order, a spawn precedes the child's first entry, a send precedes its delivery, and a report precedes its placement.|A merge by wall-clock time.|
|T4|`chain_honest_verifies`|Every record built by appends verifies against each head it had.|A verifier that rejects an empty or one-entry record.|
|T4|`chain_change_detected`|Two records with equal heads are equal (for a hash without collisions on them): so a record with any entry changed, removed, inserted or moved does not verify against a head or anchor of the original taken at or after that entry.|A check of the last link only; a chain over ids, not content.|
|T4|`chain_first_bad_exact`|The place verification reports is the first entry whose stored link differs from the digest of the entry before it, or whose position an anchor contradicts; it reports none exactly when there is none.|A verifier that always names the first entry, or the last.|
|T4|`chain_cut_fails_anchor`|A proper prefix of a record does not verify against an anchor taken after the prefix.|Truncation passing because every remaining link is valid.|
|T5|`chain_prefix_verifies`|Every prefix of a verified record verifies by itself; with the log's laws (`log_reads_lines`, `log_only_commits`), what an open reads after any crash verifies.|A chain whose last entry seals the whole file.|
|T5|`chain_ack_kept`|An acknowledged entry, with its link, is in what the next open reads (the log's `log_ack_durable` carried to entries).|A link kept in memory and written with the next entry.|
|T5|`anchor_only_acknowledged`|Every anchor is the head of acknowledged entries: for every crash, the record an open reads extends every anchor taken of it.|A parent that anchors a child's head before the child's last entry is durable.|
|T6|`replay_same_decisions`|For every run of the host model, the request rebuilt from the input entries a decision names equals the request that was decided, and the rule's answer on it equals the recorded answer.|A decision that reads a clock or a file the record lacks.|
|T6|`replay_no_effect`|In the host model, running a replay appends no entry and emits no effect action, for every record.|A replay that reruns a tool to fill a gap.|
|T6|`replay_divergence_exact`|When a replay reports a place, all decisions before it agree, the answers at it differ, `was` is the recorded answer and `now` the rule's answer there; when it reports none, all agree.|A replay that stops at the first input it cannot read and says "equal"; answers swapped.|
|T7|`replay_input_before_use`|Every input a decision entry names is an earlier entry of the record or an anchored entry of its parent.|A decision that names an entry appended after it.|
|T7|`replay_missing_is_named`|A replay over a record with an input removed answers "missing" with its place, with an input redacted "redacted" with its place, and in both cases no decision that needs it.|A default value used for a missing blob; a redaction reported as loss.|
|T8|`anchor_child_in_parent`|After a spawn and after each report, the parent's record holds the child's head at that moment; a tree verifies only when each child's record extends its last anchor.|A child rewritten after its report passing.|
|T8|`anchor_root_in_ledger`|After each anchor point of a root, the ledger holds its head; verifying a tree checks the root's record against the ledger's last head for it.|A daemon that never writes root heads, so a re-chained root verifies.|
|T8|`tree_missing_is_reported`|A tree with a child record absent verifies as "missing child", with a tombstone as "deleted", never as whole.|A walk that skips unreadable children.|
|T9|`audit_exact`|The audit's answer for a filter is exactly the effect entries of the tree that match it, each once, as a subsequence of the merged order.|A query that reads only the root; matches in file order.|
|T9|`audit_attribution_exact`|Each effect the audit returns carries the author of its intent entry, the decision entry its intent names, and the origin at the end of that entry's causes.|Every effect attributed to the root agent.|
|T10|`redact_keeps_chain`|Redacting an entry leaves the head and every other entry unchanged, and the record verifies.|A redaction that rewrites later links.|
|T10|`redact_hides_content`|After a redaction the entry's content is not readable from the record or its blobs, and a replay that needs it answers "redacted".|A redaction that only sets a flag.|
|T10|`record_holds_no_credential`|No value of the host's credential registry occurs in any entry content the host model appends (the exact values, not patterns).|A tool output that prints a key the patterns miss, stored raw.|
|T10|`delete_leaves_tombstone`|Deleting a session writes a tombstone for it in its parent's record and in the ledger before its files go; verification then reports "deleted".|A silent delete that later reads as "missing".|
|T11|`record_write_refused`|A write or delete by an agent whose real path is a record, an anchor or the ledger is refused for every set.|A broad write capability over the sessions directory.|
|T12|`export_round_trip`|Reading an export gives the record back, and it verifies to the same head.|An export that drops unknown entry kinds.|
|T12|`export_replays_same`|Replaying an imported export gives the verdict that replaying its source gives.|An export with digests but not the blobs a replay reads.|

Already proven and reused: D1 (`log_ack_durable`, `log_reads_lines`,
`log_only_commits`), H1 (`execute_after_committed`, `effect_once`,
`stream_settles_once`), H2 (`arg_repair_recorded`, `arg_repair_idempotent`),
H3 (`call_lift_reaches_current`, `call_lift_ops_in_order`,
`call_lift_idempotent`), the tree's journal replay laws (`tree_replay_sound`,
`tree_replay_spec`, `tree_snapshot_catches_up`), and the effect-life laws
(`verification/laws/once.bend`).

## 5. Core sketch

waive L11-phantom: planned files; the record pillar is spec-only
(`verification/spec/PILLARS.md`) and none of its Bend files is built yet.
Planned files (none exists yet): `verification/bend/record.bend`,
`verification/bend/replay.bend`, `verification/bend/audit.bend`:

```
type Kind:   Input{origin} | Decision{rule, inputs, answer} | Intent{effect} | Outcome{of, result}
type Entry:  Entry{seq, prev, author, cause, kind, body}      # body: digest of the content
type Head:   Head{len, digest}

append(record, draft) -> Maybe<(record, Head)>                                      # T1 T2
verify(record, anchors) -> Ok{head} | Bad{at, why}                                  # T4 T5 T8
redact(record, seq) -> record                                                       # T10
rebuild(record, decision) -> Request | Missing{at} | Redacted{at}                   # T7
replay(record, call) -> Same | Diverged{at, was, now} | Missing{at} | Redacted{at}  # T6 T7
merge(records, links) -> order                                                      # T3
audit(tree, filter) -> effects with agent, decision, origin                         # T9
```

`call` is the core's own dispatcher (entry id, request bytes), so a replay
is the same code that decided. The chain binds each entry to `prev`, the
digest of the entry before it; content lives in the commit line and in a
content-addressed blob store when large, so the record holds digests and
redaction is the removal of a blob. Rust keeps IO only: it writes each
decision at the one seam every rule call passes (`eukhe_bend::call` in
`verification/bridge/src/lib.rs`), captures clock, ids and file digests as
inputs, stores the request a model received as its parts by reference plus
one digest of the bytes sent, and publishes anchors (child heads into the
parent's commit, root heads into a ledger file the daemon owns).

## 6. Surface

Planned surface (none of these commands or views exists yet):

- Daemon and SDK: `record_get {sessionId, from, limit}`, `record_head`,
  `record_verify {sessionId, tree}`, `record_replay`, `audit_query {root,
  filter}`; every event carries the sequence of the entry it reports, so a
  client can tie what it shows to the record.
- CLI and TUI: `eukhe record verify|show|replay|audit`, `eukhe export
  --record`, a "why" view on any tool row (the decision, the capability, the
  user input behind it), a tree audit in the agents view.

## 7. Tests (with the implementation)

One per requirement, through the entries. Crash and restart: a kill between
intent and outcome, between an entry and its anchor, and in the middle of a
line; each reopened record verifies and holds the acknowledged entries.
Tamper: flip one byte, drop a line, swap two lines, cut the tail; each is
reported at the right place. Replay: every e2e session of the suite replays
to no divergence; a release gate replays a fixed corpus on the new core and
lists the decisions that changed. Real `claude-haiku-5-5` runs: a run with
two subagents is audited ("who wrote this file, from which message"), then
replayed with the network off.

## 8. Trust

Proven: the chain, the anchors, the replay's verdict, the audit's answer,
over the Bend model of a record and of the host's loop. Trusted: the hash
function (collisions), the Rust that captures inputs (a missed input shows
as a divergence in the replay tests, not in a proof), the file system under
the log's model. Tamper evidence holds against whoever cannot rewrite the
anchors, and for what was appended up to the last anchor: see questions 1
and 9.

## 9. Open questions for the user

1. Evident against whom? (a) Corruption and bugs: the chain alone. (b) The
   agent itself: records and ledger in the protected class, anchors held by
   the daemon. (c) The machine's own user or an administrator: a signing key
   outside the user's reach or an outside witness. Which is the target for
   the first version? The spec assumes (b).
2. How much is kept? Decisions with request digests and content by
   reference (assumed), or every request's full bytes? The second replays
   without the transcript and costs disk.
3. Which decisions: every rule call of the session engine (assumed), or
   only the gates (admission, stop, own-path refusal, capability)?
4. Replay scope: decisions only (assumed: exact and cheap). Should a
   release also be gated on replaying a corpus with the new core and
   reviewing every changed decision?
5. Retention and privacy: how long are records kept; is redaction to a
   digest enough for a deletion request; does a delete leave a tombstone
   (assumed) or nothing?
6. Sessions written before this pillar have no chain: start the chain at
   the upgrade with an "unverified prefix" marker (assumed), or rewrite
   them once?
7. Where is the hash computed: in Bend (the whole verifier is proven, slow
   path only) or in Rust (fast, trusted)? Assumed: Rust on append, Bend in
   the verifier.
8. One audit store for many sessions (an index the daemon keeps), or files
   only plus export (OTLP spans, for example)?
9. How often is a root anchored in the ledger: at each turn's end, spawn,
   report and close (assumed), or at every commit? It is the window in
   which a rewrite of the newest entries would not show.

## 10. Current coverage

|Id|State|Evidence|
|---|---|---|
|T1|partial|`verification/spec/harness/effect.bend`, `verification/laws/tool_call.bend`, `verification/laws/once.bend`, `src/engine/storage/src/harness/tool.rs`, `src/engine/storage/src/harness/effects.rs`, `src/engine/src/execution/ran_effects.rs`, `src/engine/storage/src/types/transcript.rs`|
|T2|partial|`src/engine/storage/src/types/transcript.rs`, `src/engine/src/storage/entries.rs`, `src/protocol/types/src/input_origin.rs`, `src/engine/src/session/observe/semantic_edges.rs`|
|T3|partial|`src/engine/storage/src/storage/jsonl/replay.rs`, `src/engine/storage/src/types/transcript.rs`, `src/engine/src/session/observe/semantic_edges.rs`|
|T4|planned|—|
|T5|partial|`src/engine/storage/src/storage/jsonl/storage.rs`, `src/engine/storage/src/storage/jsonl/replay.rs`, `src/engine/storage/src/storage/jsonl/crash.rs`, `verification/spec/durable/log.bend`, `verification/laws/log.bend`, `verification/laws/once.bend`|
|T6|partial|`verification/spec/harness/lift.bend`, `verification/laws/call_lift.bend`, `src/engine/storage/src/harness/lift.rs`, `src/engine/storage/src/tree/journal.rs`, `src/engine/storage/src/codemode/tests/replay.rs`, `src/engine/src/execution/autoresearch/store.rs`|
|T7|partial|`src/engine/storage/src/types/transcript.rs`, `src/engine/src/storage/entries.rs`, `verification/spec/harness/arguments.bend`, `verification/laws/arg_repair.bend`, `src/engine/storage/src/harness/generation.rs`, `src/engine/src/session/prompts/system_prompt.rs`|
|T8|planned|—|
|T9|partial|`src/engine/storage/src/harness/effects.rs`, `src/engine/src/execution/ran_effects.rs`, `src/protocol/types/src/effects.rs`, `src/apps/cli/src/daemon_command.rs`, `verification/laws/irreversible.bend`|
|T10|planned|—|
|T11|partial|`src/engine/src/execution/path_policy.rs`, `verification/laws/path_own.bend`, `verification/laws/path_policy/policy.bend`|
|T12|partial|`src/engine/src/storage/export.rs`, `src/engine/src/storage/import.rs`, `src/engine/src/storage/history/mod.rs`, `src/apps/cli/src/session_export.rs`, `verification/spec/contract/SPEC.md`|

Concrete remaining work: record decision requests and answers, complete
decision inputs (clock, ids, file digests and exact model-request bytes),
and add cause links from user, schedule or harness-start origins. Add a hash
chain with heads and anchors (child heads in the parent record, root heads in
a daemon ledger), record each effect's intent before it runs and exactly one
outcome, and implement verify, replay with missing/redacted inputs, and a
tree-wide audit query with per-effect agent, decision and origin. Also add
redaction to digest, credential exclusion and delete tombstones, extend
write protection beyond tool own-path rules to anchors and ledgers under
confinement, and build a standalone versioned record export and verifier.
