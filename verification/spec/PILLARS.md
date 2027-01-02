# Pillars, plans and current priorities

The current tree is the source of truth. `verification/spec/README.md` is
the requirement map for what exists and is proven; `verification/laws/`,
`verification/PROOF.bend`, `verification/bend/core_entries.txt` and `src/`
hold the evidence. This file tracks the direction and the four older
planned-pillar designs. It is not a snapshot of the tree when those designs
were first written.

As of 2027-01-02 the repository has 158 requirements, 243 law areas with
4,465 law blocks, 4,998 proof files and 160 compiled-core entries. The
current core priority order is:

1. **Proven core correctness.** Decision rules for state, money, effects,
   recovery, acceptance, authority and scheduling live in Bend with laws.
   Close the 22 test-only requirements and the mixed Rust/law requirements
   before adding surface features. Make the Rust host boundary explicit.
2. **Orchestration and efficiency.** Prove admission, scheduling, agent
   trees, budgets, exactly-once journals, compaction/autoresearch and
   workflow limits at scale: bounds, fairness, progress, recovery and cost.
3. **Unbuilt security, record and contract pillars.** The four designs below
   remain reference specifications, not implemented pillars. Capability
   confinement (C9) is required before a result can honestly be reported
   verified; the record and stable SDK contract follow the core.
4. **Secondary surfaces.** TUI, Vim, theme, phone gateway and dashboard
   have tests and some interface laws, but feature polish is not the core
   roadmap. Vim mode has a proven mode/operator machine and an abstract
   buffer model; it does not outrank core correctness.

## Built pillars

The built spec pillars are listed in `verification/spec/README.md`:
durable, rlm, harness, memory, agents, autoresearch, loop, verified,
settings, theme, once, budgets, autonomous, tree and attention. Their
requirements and law areas are the current contract. The planned-pillar
designs do not replace them.

## Planned-pillar designs

These four files were originally drafted months ago against the old tree
and its old flat crate/spec layout. They were reconciled
against the current tree on 2027-01-02: each has a current-tree audit in
section 3 and requirement-by-requirement coverage in section 10. None of
their proposed law names exists in the current law tree yet.

|Pillar|Spec|Ids|Current coverage|Builds on (proven today)|
|---|---|---|---|---|
|capability security|`security/SPEC.md`|C1..C14|0 built, 10 partial, 4 planned|path_policy, irreversible, runners, child_env, privacy, sandbox, config|
|complete replayable record|`record/SPEC.md`|T1..T12|0 built, 9 partial, 3 planned|log, tree, tool_call, call_lift, arg_repair|
|orchestration at scale|`orchestration/SPEC.md`|O1..O14|0 built, 14 partial|admission, worker_queue, workflow_admission, workflow, rlm_query, kin, child, wait, wait_any, job, task_life|
|stable SDK contract|`contract/SPEC.md`|W1..W23|0 built, 17 partial, 6 planned|replace, launcher, semver, wire, call_lift|

The id letters are provisional. Two collide with the current
`verification/spec/README.md`: `T1..T16` already name landed agent-tree
requirements and `O1..O13` already name landed once/effects requirements.
Record and orchestration must take fresh letters before they land; `C` and
`W` are unused.

## What changed from the old plan

- The old branch and directory layout are gone; current citations in the
  four designs use `verification/` and `src/` paths.
- The earlier build order contract, record, security, orchestration covered
  only those four unbuilt designs. The current project order starts with
  the proven core and orchestration/efficiency; the unbuilt pillars remain
  design work, with security confinement affecting verified claims.
- The specs are no longer silently stale: `tools/ci/check_spec_docs.py`
  runs in the fast, pre-push and full gates. It requires each pillar spec to
  carry a reconciled status line, a complete section 10 coverage table with
  states `built`/`partial`/`planned`, existing paths in its current-tree and
  coverage sections, and no old layout or branch references.

waive L11-phantom: planned files of the security and orchestration pillars.

## Interfaces between pillars

|Between|Interface|
|---|---|
|security, record|Every capability decision is a decision entry (T1) naming the capability used and its origin (C14); the record and its anchors are in the protected class (C11, T11); the record holds no credential (C8, T10).|
|security, orchestration|A limit may be set per principal; a message between agents is a send (C7) and carries its sender's label (C6); stopping a subtree (O11) and revoking in a subtree (C5) reach the same set of agents.|
|record, orchestration|A gap in a client's event stream is filled from the record (O13); scheduler decisions are entries; after a restart the scheduler is rebuilt from durable facts (O14).|
|contract, all|Every new command, event, error code and durable format of the other pillars enters the schema as an addition (W5); a feature whose loss would be unsafe is critical (W7): a capability answer, a revoke, a limit.|
|orchestration, exactly-once|One message id and one rule for "delivered once" (O7, O8).|
|orchestration, budgets|A budget refuses before a limit; one law fixes the order of refusals.|
|orchestration, loop|A loop iteration is a unit; a loop's wait is a wait-for edge (O9, O10).|
|record, verified completion|The evidence of a verdict is an input entry; the verdict is a decision entry.|
|contract, budgets|A host's budget question is a host callback in both doors (W16); a host that is gone adds nothing (W18).|
|contract, exactly-once|A host call sent again to a host that came back keeps its id (W18), so the host can do its effect once.|

## How the design specs are reviewed

- Their "what exists" sections are reconciled to the current tree; the
  historic branch name was removed. Line citations were replaced with
  current file/directory references where they moved.
- The two doors of the contract (W14 to W23) follow the user's decision of
  2026-11-11.
- Current laws and proofs live under `verification/LAWS.bend`,
  `verification/PROOF.bend` and `verification/LAWS.lock`. None of the law
  names proposed in these four specs exists there yet.
- The requirement and law lists were read once on paper by two fresh
  reviewers (a law no wrong program fails, a law that cannot hold, a
  requirement no law states, two requirements that disagree); what they
  found is folded in. That is not the review of laws: before any of these
  laws is called done, the Bend skill's steps apply to the written laws:
  mutation of the core, a blind adversary, and the blind triviality review.
