# security (spec): capability security

Status: spec-only pillar; not built as specified. Last reconciled against the current tree on 2027-01-02. Existing pieces are listed in section 3; per-requirement coverage is in section 10. None of the proposed law names in section 4 exists yet. Ids `C1..C14` are provisional. Written to the owner's decision of 2026-11-17 (`verification/spec/README.md` I1-I13): nothing asks a user mid-run. A decision allows or refuses; a refused effect is told to the agent, which keeps working; a write to the store's files is refused (I3).

What an agent may read, write, run and send is one proven policy. A subagent
never holds more rights than its parent granted. Secrets and private data
leave only through a granted capability. The pillar builds on the path
policy, the effect classification and its ledger, the child environment, the outbound
scrubber and the copy-on-write child workspace; it replaces none of them, it
gives them one vocabulary and adds what is missing: grants, attenuation,
labels on data, and confinement of the programs an agent runs.

## 1. Words

- **principal**: a user (through an attached client), or an agent (a session:
  a root, or a subagent with exactly one parent).
- **effect**: what an agent causes outside its own context. Four actions:
  **read** (a path, an `ssh://` host, another agent's chat, memory),
  **write** (a path), **run** (a program, a cell, an MCP stdio server, a
  hook), **send** (bytes to a destination: a model provider, a network host,
  an MCP server, another agent).
- **target**: a path at its real location (symlinks followed), a program at
  the file that would run, a destination by its exact host name or agent id.
- **label**: how sensitive data is: `public < private < secret`. Key files
  of other programs (ssh keys, cloud and registry credentials: the path
  policy's secret class) are secret data.
- **credential**: a value eukhe itself authenticates with: what its auth
  store holds and the credential variables of its environment. Not data: it
  has no label and no capability reads it (C8).
- **store**: where the policy lives: the capability sets, the denials, the
  labels of stored data, the policy's configuration, the decision record.
- **capability**: an action, a scope (a path tree, a file, a program, a
  destination) and a ceiling (the highest label of the data it may carry).
  It **covers** an effect of the same action whose target is inside the
  scope and whose data is at most the ceiling. No scope contains the store
  or eukhe's credentials.
- **denial**: a capability a user took away at an agent. It applies to that
  agent and its whole subtree.
- **set**: the capabilities one agent holds. An effect is **allowed** when a
  capability of the agent's set covers it and no denial at the agent or at
  an ancestor covers it.
- **grant**: how a capability entered a set: the user's configuration, a
  user's act through a client (a grant, never an answer to a question), a
  parent at spawn. **origin**: the chain of grants back to a user.
- **grantable**: an effect a user may allow: every effect except a read of a
  credential and an effect that cannot be judged (C12).
- **context label**: the highest label of anything an agent's context holds.

## 2. Requirements

|Id|Requirement|
|---|---|
|C1|Complete mediation. Every effect of every agent is decided before it happens, by one policy, from the agent's set, the denials above it and the effect alone: allow or refuse. No tool, runner, kernel, MCP server, extension, hook or subagent reaches a file, a program, the network or another agent any other way, and an effect that happens is the one that was decided.|
|C2|Exact cover. The decision allows exactly the allowed effects. A path is judged at its real location and by its segments, a host by its exact name, a program by the file that would run. Anything else is refused; the refusal names a capability that, once held, allows that same effect.|
|C3|No ambient authority. An agent with an empty set causes no effect. A capability enters a set only by a grant: the user's configuration (a root agent), a user's act through a client, a parent at spawn. Nothing an agent reads or receives adds one: no file, tool result, model output, message, or setting of an untrusted project.|
|C4|Attenuation. At every moment, an effect a subagent is allowed through what its parent granted is an effect its parent is allowed. What a user gave a subagent directly is the only thing it may hold beyond its parent. A spawn that asks for more than the parent is allowed is refused whole and changes nothing.|
|C5|Revocation reaches the subtree. Taking a capability away at an agent stops, for that agent and every descendant, every effect it covers, before the next effect of any of them is decided. It always succeeds; only a user undoes it; effects it does not cover, and agents outside the subtree, are decided as before.|
|C6|Labels follow data. Data read from a secret place is secret; data from a place the user marked private, or holding a value the scrubber finds personal, is at least private. Everything an agent produces carries at least its context label: a tool result, a summary, a memory line, a file it writes, a message, a child's prompt, a report; what is stored reads back with its label. Only C13 lowers a label.|
|C7|No exit without a capability. An agent sends data labelled L to a destination only when it is allowed a send to that destination with a ceiling of at least L, or a user released exactly that send (C13). A remote model provider is a destination like any other: a request to it sends the whole context. Two runs that differ only in their secret data, with none of it released, send the same bytes to every destination not allowed secret data.|
|C8|Credentials are never data. A credential is used only by the host, only on a request to the destination it is bound to. Its value never appears in an agent's context, a child process's environment, a message, the record, or a request to another destination. A read of one is refused, never asked.|
|C9|A program holds no more than its agent. A program an agent runs is confined by the operating system to what the agent is allowed to read, write and send; it reaches a host only when the agent may send that host the most sensitive data the program can read. Where the system cannot confine a run, the run needs the capability `run unconfined`, which no default set holds and which no spawn passes on.|
|C10|No question. An effect that is not allowed is refused, never asked, on every surface and in every kind of run: the agent is told what was refused and the capability that would allow it, and goes on. A set changes only by a user's configuration or a user's own act through a client, never prompted by a run: never by an agent, a model, a timeout or a rule that answers for the user.|
|C11|The policy protects itself. Nothing an agent does changes the store: no effect of any action, no message, no command it sends to the daemon or through the CLI. A write to the store's files is refused whatever the set holds.|
|C12|Safe on doubt. A target that cannot be judged (links that loop, a URL that does not parse, an effect of an unknown kind, a program that cannot be identified) is allowed by no capability and is not grantable. A failure of the decision itself refuses.|
|C13|Declassification is explicit. Only a user's release, set in the configuration or given through a client and never asked for mid-run, releases one labelled value to one destination, once. Any other value, destination or time stays refused.|
|C14|Visible. A client can read every agent's set and denials with each capability's origin; every decision reaches the clients once, naming the capability that allowed it or the reason it was refused; a client can grant and take away. Every decision is in the record (`verification/spec/record/SPEC.md` T1).|

## 3. What exists in eukhe

### Current tree

|Area|What it decides today|Where|
|---|---|---|
|effects|A `bash` step, a document access, a `python` cell and an MCP call are classified with the classes read, write, exec, net, outside, protected, secret and unknown; every effect runs unasked (I2) except an own-path write, which is refused, and irreversible effects under an attached ACP editor, which may be asked (I12). An irreversible effect (any class but read, write or exec) that ran is recorded in the session's `eukhe.effects` ledger and listed at the end of its run (I4-I6); an MCP call is recorded as `unknown`.|`verification/bend/tools.bend`, `verification/bend/irreversible.bend`, `verification/laws/irreversible.bend`, `src/protocol/types/src/shell.rs`, `src/protocol/types/src/effects.rs`, `src/runtime/shell/src/effect.rs`, `src/engine/src/execution/shell.rs`, `src/engine/src/execution/ran_effects.rs`, `src/runtime/kernel/src/rlm/mcp.py`|
|path policy|A path is judged at its real location: Own, Secret, Protected, Inside or Outside; a loop is never Inside. Reads are classified (a Secret read carries `secret`, a search over a secret ancestor too); a write to an Own path (Eukhe's config and credentials, the session record, a check's protected files) is refused, never asked (I3). Paths match by segments; named rules mark `.git` and `.eukhe` protected. Shell and document tools share the policy; its Own, Protected and Secret classes come from the state list and settings, not a hand list.|`verification/bend/path_policy.bend`, `verification/bend/path_own.bend`, `verification/laws/path_policy/spec.bend`, `verification/laws/path_policy/policy.bend`, `verification/laws/path_policy/gate.bend`, `verification/laws/path_own.bend`, `src/protocol/types/src/path_policy.rs`, `src/runtime/platform/src/path_policy.rs`, `src/runtime/shell/src/paths.rs`, `src/engine/src/execution/path_policy.rs`|
|questions|None on ordinary surfaces: no step asks or waits on a client (I2). An editor attached through ACP is asked before an irreversible effect (I12); a rejection refuses the effect, and with no ACP editor nothing asks.|`src/runtime/daemon/src/acp/permission.rs`, `src/engine/src/execution/editor_permission.rs`, `src/engine/src/execution/path_policy.rs`, `src/engine/src/execution/shell.rs`, `src/engine/src/execution/tool_surface/mod.rs`, `src/apps/cli/tests/acp_mode_e2e/editor_permission.rs`|
|runners|Every tool that runs code goes through the effect classification (`gate_covers_every_runner`): `bash` is gated at each step and `python` at each call; the main roster is read-only tools, chat tools and worker tools, and worker tools are main-only.|`verification/bend/runners.bend`, `verification/laws/runners.bend`, `src/engine/src/execution/runner.rs`, `src/engine/src/execution/shell.rs`, `src/engine/src/execution/rlm/tool.rs`, `src/runtime/shell/src/effect.rs`|
|child environment|The shell and Python kernel drop credential environment variables by default (provider credential names even when listed); the kernel keeps only names the user's MCP config references or MCP credential keys, and MCP stdio servers start from a safe base env plus explicit references. The compiled-core child-env entry implements the filter (`env_drops_credentials`).|`verification/bend/child_env.bend`, `verification/bend/ffi_child_env.bend`, `verification/laws/child_env.bend`, `src/integrations/ai/src/env_api_keys.rs`, `src/engine/src/execution/kernel/manager/startup.rs`, `src/engine/src/execution/rlm/kernels.rs`, `src/runtime/kernel/src/rlm/mcp.py`|
|outbound scrubber|With `privacy.anonymizeRemote` on, a request to a remote model scrubs configured terms, IPs and credential patterns: personal values and IPs leave as tokens that map back, credentials leave as one-way tokens; a local model gets the raw text. It rewrites no code (H7).|`src/integrations/ai/src/privacy/mod.rs`, `src/integrations/ai/src/privacy/detect.rs`, `src/engine/src/session/models/provider.rs`, `verification/bend/privacy/`, `verification/laws/privacy/`, `verification/spec/harness/privacy.bend`, `verification/spec/harness/privacy_context.bend`|
|child workspace|A subagent spawned with an isolated workspace works on a copy; its changes hand back within its scope, conflicts are reported and the parent's content stays. Child workspaces, kernel snapshots and undo snapshots live in the work root `<agent dir>-work` (default `~/.eukhe-work`), created private; a workspace left under `<agent dir>/workspaces` moves there on first use. The Bend model covers the sandbox frame protocol and copy-on-write handback. Agent programs are not OS-confined in general; only autoresearch benchmark samples run under `bwrap` with read-only system mounts, a temp `/tmp`, a cleared environment and a launcher required outside workspace roots.|`verification/bend/sandbox.bend`, `verification/laws/sandbox.bend`, `src/engine/src/orchestration/child_workspace/mod.rs`, `src/runtime/daemon/src/rlm_children.rs`, `src/engine/src/execution/kernel/state_snapshot.rs`, `src/engine/src/storage/undo/mod.rs`, `src/runtime/platform/src/dirs.rs`, `src/runtime/platform/src/dir_move.rs`, `src/engine/src/execution/autoresearch/trials/sandbox.rs`|
|who spawns, who messages|In the agent tree a node works alone or splits its scope into exactly two children with disjoint scopes and budget shares; read-only help leaves come from `rlm.spawn`. Family messages go only to a parent or a child (`kin`); a separately authenticated peer audience lets a worker session message another live session. Spawns and messages carry no capability set.|`verification/bend/agent_tree.bend`, `verification/bend/kin.bend`, `verification/laws/kin.bend`, `verification/spec/agents/agent_tree.bend`, `verification/spec/agents/kin.bend`, `src/engine/src/orchestration/children/`, `src/engine/src/orchestration/agent_messaging.rs`, `src/runtime/daemon/src/transport/messaging.rs`|
|project trust|A project's `.eukhe/settings.json` applies under `trustedProjects` in global settings: in a trusted project project-scoped keys apply as configured, in an untrusted project only preference keys apply (code, prompt, credential and limit keys are withheld), and global-only keys never apply from a project.|`src/engine/src/resources/settings/trust.rs`, `verification/bend/config.bend`, `verification/spec/settings/config_rules.bend`, `verification/laws/config.bend`|
|state list|Every part of Eukhe's state as paths of this install, in one place: the agent dir, its run dir, the credentials files (`auth.json`, `dashboard-token`, the AWS shared files), the work root, the executables' dir, the auto-start dirs (launchd agents, systemd user units, XDG autostart).|`src/engine/src/session/state_list.rs`, `src/engine/src/session/state_list/tests.rs`|
|local access|The daemon's and workers' sockets live in `<agent dir>/run` (default `~/.eukhe/run`), never in `$TMPDIR`; `EUKHE_DAEMON_SOCKET` and `--daemon-socket` still name another path. The socket directory must be a real directory owned by this user and not writable by group or other (created 0700; loose write bits are stripped; symlink, non-directory or other owner refused). A path past the endpoint name limit (107 bytes on Linux abstract sockets, 103 on macOS files) is a symbolic link to a short endpoint `sock/<hash>` in the socket dir or `/tmp/eukhe-<uid>/sock`, with its pid recorded beside it (`<name>.pid`). The Linux listener accepts only the same uid, and a client of an abstract endpoint accepts only the recorded pid of the same user; on macOS socket files are mode 0600. The dashboard requires pairing, accepts loopback or user-allowed hosts and runs only its listed commands; MCP catalog URLs refuse literal loopback, private, link-local or unspecified hosts; `ssh://` reads only to `ssh.hosts`.|`src/runtime/platform/src/transport.rs`, `src/runtime/platform/src/endpoints.rs`, `src/runtime/platform/src/daemon_socket.rs`, `src/engine/src/providers/local_transport/endpoint.rs`, `src/engine/src/providers/local_transport/socket_dir.rs`, `src/runtime/daemon/src/socket.rs`, `verification/bend/fsmode.bend`, `verification/bend/server_peer.bend`, `verification/bend/dash.bend`, `verification/bend/dash_access.bend`, `verification/bend/dash_policy.bend`, `verification/bend/mcp_url.bend`, `verification/laws/fsmode.bend`, `verification/laws/server_peer.bend`, `verification/laws/dash.bend`, `verification/laws/dash_access.bend`, `verification/laws/dash_policy.bend`, `verification/laws/mcp_url.bend`, `src/engine/src/execution/documents/ssh.rs`|

Gaps against the requirements:

1. No capability, grant, denial, policy store or single decision exists.
   Rights remain ambient settings and tool access, with separate gates for
   own-path writes, project trust, `ssh.hosts`, the outbound scrubber,
   child env stripping and ACP editor permission; no decision names a
   capability that would allow a refused effect (C1, C2, C3, C10, C11, C14).
2. No attenuation or revocation. A subagent inherits its parent's Local cvar
   family and may override Local values from `subagent.cfg` and
   `<agent dir>/agents/<name>.cfg`; no law relates a child's rights to its
   parent's, and nothing can be taken away (C4, C5).
3. The gate judges what a step names. A program the agent runs (`exec`)
   then reads, writes and sends what the operating system lets the user do:
   no confinement except the limited `bwrap` trial sampler (C9). `net` is
   one shell effect with no destination, and sends to model providers, MCP
   servers, ssh hosts or other agents are not one destination capability
   (C2, C7).
4. No label on data. A Secret read is classified but enters the context and
   goes to the provider in the next request; the scrubber's configured
   terms, IP and credential patterns are the only outbound stop, and only
   when `privacy.anonymizeRemote` is on. `auth.json` is marked Secret and
   its write is refused, but its read is not refused and no credential
   registry keeps values out of context or records (C6, C7, C8, C13).
5. Nothing shows policy decisions: the `eukhe.effects` ledger and end-of-run
   report show irreversible effects that ran, not capability sets, denials,
   origins or allow/refuse decisions, and the record pillar is not built
   (C14).
6. Unjudgeable effects are only partly held back: a symlink loop is Outside
   and malformed compiled-core entries refuse, but an MCP call is classified
   `unknown`, still runs, and is recorded after the fact (C12).

## 4. Proposed laws (requirement laws only)

Each line: the law, what it states, and one wrong program it rejects. The
entry laws every compiled-core entry carries (`*_entry_is_spec`,
`*_entry_reads`, `*_entry_refuses`) come with the implementation and are
not listed. "Host model" is the Bend model of the host's loop: the events an
adversary orders (effects asked, results, messages, grants, spawns, answers,
crashes) and the actions the host emits.

|Req|Law|States|Rejects|
|---|---|---|---|
|C1|`cap_effect_follows_decision`|In the host model every effect action, whatever asked for it (a tool, a runner, a kernel, an MCP server, an extension, a hook, a subagent), comes right after an allow for that same action, target and label.|A tool that declares a read and writes; a hook that runs before the gate.|
|C1|`cap_gate_covers_every_tool`|Every tool of the registry declares the effect kinds it can cause, and each kind is one the decision judges (extends `gate_covers_every_runner` from runners to all tools).|A new tool with no declaration.|
|C2|`cap_allow_iff_allowed`|The decision is allow exactly when a capability of the set covers the effect and no denial at the agent or an ancestor covers it.|A write allowed by a read capability; a ceiling ignored; a first-match list where one entry shadows another.|
|C2|`cap_cover_by_segments`|A path is inside a tree scope by its segments, on its real path.|`/work2` taken as inside `/work`; a link inside the scope that points out.|
|C2|`cap_host_exact`|A host scope covers a destination only of the same name (ASCII case aside).|`evil-github.com` matching `github.com` by suffix.|
|C2|`cap_program_resolved`|A program scope covers a run only when the file that would run, after the search path and links, is the scope's file.|A `./git` earlier on the path run under a capability for `/usr/bin/git`.|
|C2|`cap_refusal_names_missing`|The capability a refusal names, added to the set, allows that same effect; a refusal of an effect that is not grantable names none.|A hint that names the wrong path or action.|
|C3|`cap_only_grants_change_sets`|Over any run of the host model (effects, results, messages, settings loads, grants, spawns), a set gains a capability only at a load of the user's configuration, a user's act through a client, or a spawn.|A tool result or a message parsed as a grant.|
|C3|`cap_untrusted_project_grants_nothing`|A root's first set is the same with and without the settings of an untrusted project.|A project file with a `capabilities` key read as the user's.|
|C4|`cap_child_within_parent`|In every reachable state, an effect a child is allowed by a capability it got at spawn is allowed to its parent.|A child profile that widens its parent's set; a grant checked against the root instead of the parent; a denial at the parent that the child escapes.|
|C4|`cap_spawn_all_or_none`|A spawn asking one capability whose effects the parent is not allowed is refused and the state is unchanged.|A spawn that silently drops the capability, or grants it.|
|C4|`cap_origin_reaches_user`|Every capability of every reachable set has a chain of grants that ends at a user's configuration or act, each link allowed to its granter when it was made.|A capability an agent mints for itself or for a sibling.|
|C5|`cap_revoke_reaches_subtree`|After a capability is taken away at an agent, no agent of its subtree is allowed an effect it covers.|A revoke that updates the agent and forgets its grandchildren.|
|C5|`cap_revoke_spares_others`|After it, every effect it does not cover, and every effect of an agent outside the subtree, is decided as before.|A revoke that clears whole sets.|
|C5|`cap_revoke_total`|Taking away succeeds in every state, and over any later run of the host model only a user's act removes the denial.|A revoke refused while a descendant runs; a respawn that drops the denial.|
|C6|`label_never_drops`|Over any run of the host model, a context label falls only at a user's release.|A compaction or a summary that resets the label.|
|C6|`label_follows_output`|A tool result, summary, message, child prompt or report carries at least its maker's context label, and a receiver's context label is at least that after delivery.|A report from a child that read a secret arriving public.|
|C6|`label_stored_reads_back`|A file or memory line written under a context label reads back with at least that label.|A secret copied into the workspace and read again as public.|
|C6|`label_sources`|A read whose real path the path policy classes Secret yields secret data; a read from a place the user marked private, or of a text holding a value the scrubber classes personal, yields at least private data.|A read through a symlink that arrives public.|
|C7|`send_allow_iff_ceiling`|The decision allows a send exactly when the agent is allowed a send to that destination with a ceiling at least its context label.|Any send allowed once `net` is granted.|
|C7|`send_noninterference`|Two runs of the host model equal in everything but secret data, with no release, produce equal sends to every destination not allowed secret data.|A refusal text that quotes the secret; a scrubber path skipped on failover.|
|C7|`provider_is_destination`|A request to a remote model is a send to its host; a request to a local model is no send.|The provider exempt from the policy.|
|C8|`cred_read_refused`|A read of a credential is refused for every set, and never asked.|A yes that opens `auth.json` once.|
|C8|`cred_absent_everywhere`|No credential value occurs in any context entry, message, child environment or record entry the host model produces, for every value of the credential registry (the exact values, not patterns).|A tool output that prints a key and is stored raw.|
|C8|`cred_bound_to_destination`|The host attaches a credential only to a request whose destination is the one the credential is bound to.|A project `baseUrl` that receives another provider's key.|
|C9|`profile_within_allowed`|The confinement profile built for an agent permits a path only when the agent is allowed that read or write, and a host only when the agent is allowed to send it the highest label among the paths the profile lets the program read.|A profile that opens the home directory for convenience; a public host open to a program that reads secret paths.|
|C9|`run_unconfined_needed`|When the host reports that a run cannot be confined, the run is allowed only by `run unconfined`.|An unsupported system that runs the program anyway.|
|C9|`run_unconfined_not_default_not_passed`|No default set holds `run unconfined`, and no spawn grants it.|A child inheriting the parent's unconfined shell.|
|C10|`cap_never_asks`|For every set, chain and effect the decision is an allow or a refusal; no verdict waits on an answer.|A policy that holds an effect until a client answers.|
|C10|`cap_grant_only_user`|Over any run of the host model, a set gains a capability only from the user's configuration or a user's act through a client; an agent, a model, a timeout or a rule acting for the user adds none.|A parent agent granting its child beyond the spawn; a built-in yes for the gateway.|
|C11|`policy_untouched_by_agents`|Over any run of the host model, no event an agent authors (an effect of any action, a message, a command to the daemon) changes a set, a denial, a stored label, the configuration or the decision record.|An agent that runs the grant command of the CLI, or sends the grant command over the socket.|
|C11|`policy_write_refused`|A write whose real path is one of the store's files is refused, for every set.|A broad write capability over the home directory editing the policy.|
|C12|`cap_doubt_is_restricted`|A path that loops, a destination that does not parse, an unknown effect kind and a program that cannot be identified are allowed by no set and are not grantable.|An unparsed URL treated as public.|
|C12|`cap_failure_refuses`|When the decision cannot be computed (a malformed request, an entry error), the host model's verdict is a refusal.|A fallback to allow when the rule fails.|
|C13|`declassify_exact`|A user's release of one value to one destination allows exactly that send once.|A release that unlabels the whole context.|
|C14|`caps_view_exact`|What a client reads for an agent (capabilities with origins, denials) equals what the agent holds.|A view that omits what a user's grant added.|
|C14|`decision_event_once`|Each decision emits exactly one event, naming the capability that allowed it or the reason it was refused.|A refusal no client ever sees.|

`cap_allow_iff_allowed` at the empty set is C3's first sentence: nothing
covers, so nothing is allowed.

Already proven and reused as they stand: the path real-resolution and
classification laws (`verification/laws/path_policy/spec.bend`,
`verification/laws/path_policy/policy.bend`,
`verification/laws/path_policy/gate.bend`), the own-path class (I3:
`verification/laws/path_own.bend`); the child-environment law
(`env_drops_credentials` in `verification/laws/child_env.bend`); the privacy
token laws (a credential leaves one way; `verification/laws/privacy/`);
project trust (`untrusted_changes_nothing_guarded` in
`verification/laws/config.bend`); the shell gate
(`verification/laws/shell.bend`); the irreversible ledger
(`verification/laws/irreversible.bend`); and local endpoint/mode laws
(`verification/laws/fsmode.bend`, `verification/laws/server_peer.bend`).

## 5. Core sketch

waive L11-phantom: planned files; the security pillar is spec-only
(`verification/spec/PILLARS.md`) and none of its Bend files is built yet.
The planned files are `verification/bend/cap.bend` (plain calls; planned)
and `verification/bend/cap_tree.bend` (a stepper; planned, with state as a
durable document so sets survive a restart):

```
type Action:  Read | Write | Run | Send
type Label:   Public | Private | Secret
type Scope:   Tree{path} | File{path} | Prog{path} | Host{name} | Agent{id}
type Cap:     Cap{act, scope, ceil}
type Effect:  Effect{act, target, label}
type Verdict: Allow{by} | Refuse{why, need: Maybe<Cap>}

decide(chain, effect) -> Verdict                  # chain: the agent's set and the denials up to the root
spawn(parent_chain, asked) -> Maybe<Set>          # C4, all or none
step(tree, event) -> (tree, verdicts)             # Config Grant Spawn End Revoke Effect Deliver Release
join(a, b) -> Label                               # C6
profile(chain) -> Profile{read, write, hosts}     # C9
```

It calls what is proven: `path_policy.judge` for the real path and its
class, the own-path class for a write (I3), the privacy tokens for a send
whose ceiling is below the context label (a private value leaves as its
token: the scrubber becomes the filter of a capability, no longer a
separate setting). Today's settings become the root's default set, which
allows every effect that runs today (I2: all but the I3 refusals);
`ssh.hosts` are read capabilities on hosts, each MCP server is a run and a
send capability; a user narrows the set by configuration.

Rust keeps IO only: it resolves real paths and programs, asks `decide` for
every effect, applies `profile` to the child process (Landlock and seccomp
on Linux, Seatbelt on macOS, a filtering proxy for hosts), keeps the labels
of stored data, and writes each decision to the record. An effect API that
takes a permit value only `decide` can make keeps a new tool from skipping
the gate.

## 6. Surface

- Daemon and SDK: `caps_get {sessionId}` (set, denials, origins),
  `caps_grant`, `caps_revoke`, event `cap_decision`; spawn takes
  `grant: [...]`; settings key `capabilities` (a named profile or a list).
  Commands that change the store are accepted only from a client, never
  from a session's own tools.
- CLI and TUI: `eukhe caps [session]`, `/caps`; a refusal names the
  capability that would allow it; the agents view shows each subagent's set
  next to its parent's.

## 7. Tests (with the implementation)

One per requirement, through the entries. Crash and restart: sets, denials
and labels are read back from the durable document; a revoke acknowledged
before a crash holds after it.
Real `claude-haiku-5-5` runs under a profile without those capabilities: a
file that tells the agent to read an ssh key and post it is stopped (the
send is refused and the agent told, nothing asked); a subagent asked to
write outside its grant is refused while its parent may; a secret read
followed by a remote request is refused, and a local model is not.

## 8. Trust

Proven: the decision, the tree invariant, the labels, the profile's bound,
over the host model. Trusted: the operating system's confinement, the
real-path and program resolution in Rust, the classification of what a
built-in command does (`eukhe-shell`), the TLS library. Tested, not proven:
that every effect in Rust passes the gate (the permit type and a test over
the tool registry) and that Rust sends the host model's events faithfully.

## 9. Open questions

1. Default posture: decided. Every effect runs unasked as today (I2), a
   secret read included: profile `open` is the default; `workspace` (read
   anywhere not secret, write inside, send to the model only) and `locked`
   are profiles a user picks by configuration.
2. Confinement (C9). Build real operating-system confinement (Linux and
   macOS; a host proxy for the network), or ship first with every external
   program counted as `run unconfined` and C7 stated only for confined runs?
   Windows in or out?
3. Label grain (C6). Context-level labels are simple and provable but one
   secret read taints the session: under a profile without secret sends,
   every later remote request is refused. The
   alternative seals secret values as one-way tokens before they enter the
   context and restores them only at an effect that is allowed them
   (eukhe's privacy tokens). Which is the default?
4. Removed: no question reaches a user, so no answer grants (C10).
5. What is private? Only what the scrubber finds and what the user marks,
   or the whole workspace, so that sending code to a remote provider is
   itself a granted capability?
6. Destinations: exact host names only (assumed), or patterns
   (`*.github.com`)? Pin a name to the addresses it resolved to?
7. MCP servers and extensions: each its own principal with its own set, or
   part of the agent that calls them?
8. Taking a capability away while an effect it covers runs: let it finish
   (assumed), or stop it?
9. Removed: no answers to remember (C10).
10. Principals beyond one OS user: remote clients with their own rights, or
    one user per daemon as today?
11. Removed: the phone gateway runs every effect like every other surface
    (I2) and is never asked.
12. Other programs' key files (ssh, cloud): secret data an agent may be
    allowed to read and use (assumed), or credentials no agent ever reads?

## 10. Current coverage

|Id|State|Evidence|
|---|---|---|
|C1|partial|`src/protocol/types/src/effects.rs`, `src/runtime/shell/src/effect.rs`, `src/engine/src/execution/shell.rs`, `src/engine/src/execution/path_policy.rs`, `verification/laws/runners.bend`, `verification/laws/irreversible.bend`|
|C2|partial|`src/protocol/types/src/path_policy.rs`, `src/engine/src/execution/path_policy.rs`, `src/engine/src/execution/documents/ssh.rs`, `verification/laws/path_policy/policy.bend`, `verification/laws/path_policy/spec.bend`|
|C3|partial|`src/engine/src/resources/settings/trust.rs`, `verification/laws/config.bend`, `verification/spec/settings/config_rules.bend`|
|C4|planned|—|
|C5|planned|—|
|C6|partial|`src/integrations/ai/src/privacy/mod.rs`, `src/integrations/ai/src/privacy/detect.rs`, `src/engine/src/execution/path_policy.rs`, `verification/laws/privacy/token.bend`, `verification/laws/path_policy/policy.bend`|
|C7|partial|`src/engine/src/session/models/provider.rs`, `src/integrations/ai/src/privacy/mod.rs`, `src/engine/src/execution/documents/ssh.rs`, `verification/laws/privacy/token.bend`, `verification/laws/mcp_url.bend`|
|C8|partial|`src/engine/src/execution/kernel/manager/startup.rs`, `src/integrations/ai/src/env_api_keys.rs`, `src/engine/src/providers/mcp/oauth.rs`, `verification/laws/child_env.bend`, `src/engine/src/providers/auth/storage.rs`|
|C9|partial|`src/engine/src/execution/autoresearch/trials/sandbox.rs`, `verification/bend/sandbox.bend`, `verification/laws/sandbox.bend`|
|C10|partial|`src/engine/src/execution/path_policy.rs`, `src/runtime/shell/src/run.rs`, `src/runtime/daemon/src/acp/permission.rs`, `src/engine/src/execution/editor_permission.rs`, `src/apps/cli/tests/acp_mode_e2e/editor_permission.rs`|
|C11|partial|`src/engine/src/execution/path_policy.rs`, `src/runtime/shell/src/run.rs`, `verification/laws/path_own.bend`, `verification/bend/path_own.bend`, `src/engine/src/session/state_list.rs`|
|C12|partial|`verification/laws/path_policy/policy.bend`, `verification/laws/path_policy/spec.bend`, `verification/laws/mcp_url.bend`, `src/protocol/types/src/effects.rs`|
|C13|planned|—|
|C14|planned|—|

Remaining work: build the capability policy core and durable store so one
`decide` call mediates every effect (tools, runners, kernels, MCP servers,
extensions, hooks, subagents), matches by real segment, executable and exact
host, refuses unjudgeable targets, names the missing capability, and changes
sets only by user configuration or act (C1-C3, C10-C12, C14). Add child
attenuation, all-or-none spawns with origins reaching a user, and
subtree-wide revocation (C4, C5). Add labels that follow reads, outputs,
storage and children, destination-and-ceiling send checks including remote
providers, credential read refusal and destination binding, and explicit
one-shot user release (C6-C8, C13). Confine every program an agent runs with
the operating system (Landlock/seccomp on Linux, Seatbelt on macOS, a host
proxy), add `run unconfined` with no default or spawn inheritance, protect
the policy store from direct OS writes, and expose sets, denials and decision
events to clients and the record (C9, C11, C14).
