# orchestration (spec): orchestration at scale

Status: spec-only pillar; not built as specified. Last reconciled against the current tree on 2027-01-02. Existing pieces are listed in section 3; per-requirement coverage is in section 10. None of the proposed law names in section 4 exists yet. Ids `O1..O14` are provisional: `O1..O13` already name the landed once/effects requirements in `verification/spec/README.md`, so this pillar needs fresh ids before it lands.

Many agents, loops and workflows run at once and nobody watches them. Each
gets its turn; none waits forever; no two wait on each other; no message is
lost or delivered twice; every queue has a bound and says so when it is
full; nothing starts past a limit. The pillar builds on provider admission,
the family cap, the workflow scheduler, the waits, the jobs, the session
tree and the kin rule; it adds what is missing: one scheduler across trees,
fairness, bounds on every queue, a wait-for rule across agents, and a
bounded mailbox with returns.

## 1. Words

- **unit**: anything that asks to run: a session's turn, a subagent, a loop
  iteration, a workflow step, a background job, a model request.
- **tree**: a root session and all its descendants. The tree is the
  **tenant**: fairness is between trees, order inside a tree.
- **class**: interactive (a person waits) or background.
- **limit**: a number of units that may run at once, per scope: the daemon,
  a tree, a provider. A unit **counts** under every limit on its path while
  it runs; a unit blocked in a wait does not count (O9). **admit**: start a
  unit, counting it under all its limits in one step, or under none.
- **eligible**: a waiting unit that every limit on its path has room for,
  with no earlier unit of its tree and class that needs the same limits
  still waiting. **passed**: an eligible unit is passed each time another
  unit is admitted while it is eligible.
- **queue**: where units or messages wait. **bound**: the most a queue
  holds. **mode**: what a queue does at its bound: **refuse** (answer
  "full" at once, changing nothing) or **hold** (keep the sender waiting
  until there is room).
- **message**: bytes from one agent to another, with an id. **accepted**: the
  sender got an acknowledgement. **delivered**: the target's context has it.
  **returned**: the sender is told it could not be delivered, and why.
- **wait-for**: a waits for b when a cannot go on until b does something.
- **act**: a tool call with its result, or an accepted progress note (the
  work ledger of `verification/bend/progress.bend`).

## 2. Requirements

|Id|Requirement|
|---|---|
|O1|Admission. A unit starts only when every limit on its path has room: the daemon's, its tree's, its provider's. A unit, or a batch as a whole, that cannot start waits in its tree's queue; when that queue is at its bound it is refused instead. A refusal comes in the step of the offer, names the full queue and a limit that had no room, and changes nothing, so a retry is safe.|
|O2|Slots are conserved. The units that count under a limit never exceed it. A unit that ends, is stopped, or whose process dies stops counting under every limit on its path, once, and in that same step the freed room goes to eligible units.|
|O3|Every queue is bounded. Each queue has a declared bound it never passes and a declared mode at the bound. Below the bound an offer that cannot be served at once is queued, never refused. Nothing is dropped in silence: every unit offered is waiting, running, ended, withdrawn or refused; every message is as O7 says.|
|O4|No starvation between trees. An eligible unit is passed by at most a bounded number of admissions of its own class from other trees (one per other tree, for equal weights), whatever the others queue. Inside a tree, units of one class that need the same limits start in the order they arrived.|
|O5|Interactive first, background still served. While an interactive unit is eligible, a background unit is admitted ahead of it only when it is the oldest eligible background unit of that scope and a bounded number of interactive admissions were made since a background unit last went ahead so. So background work passes a person's turn at most once per bound, and the oldest background unit never waits forever.|
|O6|Work-conserving. After every step no waiting unit is eligible: room and a unit that could use it never both remain.|
|O7|No lost message. An accepted message is delivered to its target exactly once, or returned to its sender with the true reason (the target ended, was deleted, or refused it). A busy target queues it; a target that becomes idle takes its oldest queued message in that step; a parked one is woken. A crash of either side loses none.|
|O8|No duplicate, in order. A message redelivered after a crash or a retry is recognised by its id: the target sees each id once. Messages from one sender to one target are delivered in the order they were accepted; a report never overtakes what its sender sent before it.|
|O9|No deadlock. The wait-for relation among agents, loops, workflows and tasks never holds a cycle: a wait that would close one is refused with the cycle, and a message to an agent that waits on its sender ends that wait. A unit is counted under all its limits in one step or under none. A unit blocked in a wait counts under no limit, so what it waits on can start; when the wait ends it is admitted again ahead of every unit that arrived after it began to wait.|
|O10|Every wait has an exit. A wait is accepted only when something it watches still runs or it has a deadline; a wait on nothing is refused at once. When the last thing a wait watches ends or dies, the wait ends in that step. A running unit that records no act within its stall bound is ended and stops counting; a unit waiting in a queue or in a wait is never ended as stalled.|
|O11|Stopping scales. Stopping an agent ends exactly the units of its subtree, within a bound that grows with the subtree's size. Outside the subtree nothing changes but what follows from it: the freed room goes to eligible units, its undelivered messages return to their senders, waits on its agents end.|
|O12|Control is never queued. A status request is answered in the step it arrives, with the true state; a stop takes effect; neither takes a slot or a place in a queue. A saturated daemon can always be inspected and stopped.|
|O13|A slow reader hurts only itself. What a client receives depends only on the events and on its own reading: a client that reads slowly never delays an agent and never changes what another client receives. A client that lags less than the ring holds receives every event; past that, what it missed is marked as a gap with its range, and the gap can be read back exactly from the record.|
|O14|Survives restart, and is visible. After a daemon restart the scheduler's state is rebuilt from durable state: no unit lost, none admitted twice, order kept, dead holders no longer counted. For every waiting unit a client can read why it waits: a limit that is full, its place in the order, the units that hold that limit; each of them true.|

## 3. What exists in eukhe

### Current tree

|Area|What it decides today|Where|
|---|---|---|
|provider admission|Per provider: at most `providerMaxInFlight` requests (unlimited when unset); FIFO per class; a background request only while no interactive request holds or waits; on a capped provider an interactive request preempts background holders; past `providerMaxQueued` (default 64) the next offer is refused at once (`AdmissionRejected`, queue full). Laws: `admission_capacity`, `admission_fifo`, `admission_no_lost_wakeup`, `admission_preempts`, `admission_every_ticket_ends`, `admission_background_yields`.|`verification/bend/admission.bend`, `verification/bend/ffi_admission.bend`, `verification/laws/admission.bend`, `src/engine/src/session/admission.rs`, `src/engine/src/session/admission/live.rs`, `src/engine/src/session/admission/offer.rs`, `src/runtime/daemon/src/models/provider_admission.rs`|
|agent tree|An agent works alone or splits into exactly two children, each owning a scope; configured `max_depth`, `max_nodes`, budget room and deadline bound splits and child halves; a settled child charges its parent its subtree spend; cancel/fail quiet the subtree; read-only help leaves crown the tree without a write scope.|`verification/bend/agent_tree.bend`, `verification/bend/ffi_agent_tree.bend`, `verification/spec/agents/agent_tree.bend`, `verification/laws/agent_tree.bend`, `src/engine/src/orchestration/children/tree/mod.rs`, `src/engine/src/orchestration/children/task.rs`|
|workflow|A workflow run's concurrency is its size's limit (3, 6 or 12) capped by `subagentMaxConcurrency`; ended calls replay, live calls reattach, cached answered calls reuse, uncached calls spawn within the pool; a failure spares siblings. The Bend model keeps a finite call pool, while current `WorkflowLimits` exposes only `concurrency`.|`verification/bend/workflow.bend`, `verification/bend/workflow_admission.bend`, `verification/laws/workflow/model.bend`, `verification/laws/workflow_admission.bend`, `src/engine/src/orchestration/workflow/mod.rs`, `src/engine/src/orchestration/workflow/size.rs`, `src/engine/src/orchestration/workflow/run_task.rs`, `src/protocol/types/src/workflow.rs`|
|sub-model calls|`rlm.query`/`query_batch`: query budget first, then the concurrency cap and width cap, then waves covering every call once, in order; a result cut stays UTF-8 safe and within `max_bytes`.|`verification/bend/rlm_query.bend`, `verification/bend/ffi_rlm_query.bend`, `verification/laws/rlm_query.bend`, `verification/spec/rlm/query.bend`, `src/engine/src/execution/rlm/query.rs`|
|messages|Family messages go only to a parent or an own child (not self or across trees); an admitted message is queued while the target is busy, delivered when idle, and wakes a parked target (the compiled kin landing). Rust also has direct peer sends (`agent_message.send_peer`) and a children-only `target="all"` broadcast outside the kin relation laws, caps pending messages per target at 20 and message size at 16,384 chars, but has no duplicate-id check or return-with-reason rule.|`verification/bend/kin.bend`, `verification/bend/ffi_kin.bend`, `verification/laws/kin.bend`, `verification/spec/agents/kin.bend`, `src/engine/src/orchestration/agent_messaging.rs`, `src/runtime/daemon/src/transport/agent_message_delivery.rs`, `src/runtime/daemon/src/agent_message_ingest.rs`, `src/runtime/daemon/src/agent_messaging/message.rs`|
|reports|Each subagent reports exactly once; a withdrawn report is resubmitted under a new id; a stalled or unreachable child is detected and reported.|`verification/bend/child.bend`, `verification/laws/child/model.bend`, `verification/laws/child/run.bend`, `verification/laws/child/entry.bend`, `src/engine/src/orchestration/children/task.rs`, `src/engine/src/orchestration/children/watch.rs`, `src/runtime/daemon/src/rlm_children/durable_host.rs`|
|submissions|A submission is queued, placed, then done or unanswered, and never moves back.|`verification/bend/submission.bend`, `verification/laws/submission.bend`, `verification/spec/durable/task_life.bend`, `src/engine/src/session/submission.rs`, `src/engine/src/session/submission/queue.rs`, `src/engine/storage/src/harness/inbox.rs`|
|waits|A wait ends once, by its event, its deadline or a cancel; wait-any refuses a wait on nothing and caps at 30 minutes; a settled job's result is delivered once; a child watch ends on a settled child.|`verification/bend/wait.bend`, `verification/bend/wait_any.bend`, `verification/laws/wait.bend`, `verification/laws/wait_any.bend`, `verification/laws/job_wait.bend`, `verification/spec/durable/wait_any.bend`, `src/engine/src/execution/rlm/wait.rs`, `src/engine/src/orchestration/children/watch.rs`|
|tasks|Joins follow failFast or allSettled; an abort marks exactly the owned live tasks; the durable scheduler keeps checkpoints and outcomes across resume and refuses a join that would form a wait cycle among tasks (Rust).|`verification/spec/durable/task_life.bend`, `verification/laws/task_life.bend`, `src/engine/storage/src/harness/scheduler/execution.rs`, `src/engine/storage/src/harness/scheduler/cascade.rs`, `src/engine/storage/src/harness/scheduler/state.rs`|
|jobs|A job's feed, kill and blocking wait; an agent-stopped or result-taken job never wakes the session while other ends do; a rewind stops orphaned jobs.|`verification/bend/job.bend`, `verification/bend/job_notice.bend`, `verification/laws/job.bend`, `verification/laws/job_wait.bend`, `verification/laws/job_notice.bend`, `verification/spec/durable/job_notice.bend`, `src/engine/src/orchestration/jobs/mod.rs`, `src/engine/src/execution/rlm/jobs.rs`, `src/runtime/daemon/src/job_notices.rs`|
|supervisor|Restart budget with backoff; an orphaned worker hands over resumable work and exits when its window is due; stale busy evidence vetoes boot revival; idle shutdown commits only when every gate is closed.|`verification/bend/supervise.bend`, `verification/bend/orphan.bend`, `verification/bend/revive.bend`, `verification/bend/launcher.bend`, `verification/laws/supervise.bend`, `verification/laws/orphan.bend`, `verification/laws/revive.bend`, `verification/laws/launcher.bend`, `src/runtime/daemon/src/supervisor/restart_budget.rs`, `src/runtime/daemon/src/supervisor/revival_gate.rs`, `src/runtime/daemon/src/supervisor/idle_shutdown.rs`, `src/runtime/daemon/src/supervisor/adoption.rs`, `src/runtime/daemon/src/hosting/supervisor_lost.rs`, `src/runtime/daemon/src/hosting/work_gate.rs`|
|daemon back-pressure|One worker holds 128 in-flight client permits then answers `worker_overloaded`; a client connection dispatches 64 commands and holds 32768 outbound frames; the broadcast event ring and targeted event queue each hold 4096 and drop (logging a lag) for a lagging reader; control and watch routes take no worker permit, though a full worker command channel makes them wait until timeout; no law covers these Rust constants.|`src/runtime/daemon/src/transport/backpressure.rs`, `src/runtime/daemon/src/supervisor/routing.rs`, `src/runtime/daemon/src/supervisor/clients.rs`, `src/runtime/daemon/src/supervisor/subscribers.rs`, `src/runtime/daemon/src/supervisor.rs`, `src/runtime/daemon/src/protocol.rs`, `src/runtime/daemon/src/worker/connection.rs`|

Gaps against the requirements:

1. No daemon-wide or tree-aware scheduler: provider admission is one FIFO
   per class for the whole daemon, with no tree tenant, weights or bounded
   bypass (O1, O4), and no daemon-wide limit on live agents or workers
   (O1; the per-tree bounds are the agent-tree `max_depth`/`max_nodes` and
   the workflow/rlm concurrency caps). No offer is admitted, queued or
   refused as a whole batch in one step (O1).
2. Provider priority is strict: background work is admitted only while no
   interactive work holds or waits and is preempted on a capped provider
   (`admission_background_yields`, `admission_preempts`), so a steady
   interactive load can starve background work (O5).
3. Queues are only partly bounded: the provider queue (64), worker
   assignment queue (`workerQueueBound`, default 64) and per-target agent
   message queue (20) have bounds, but the session inbox `pi.inbox` is an
   unbounded list (`src/engine/storage/src/harness/inbox.rs`), and no law
   covers the worker/message bounds or conservation of every queue's
   outcomes (O3).
4. Messages lack the delivery contract: Rust adds direct peer sends and a
   children-only broadcast outside `verification/laws/kin.bend`; there is
   no accepted = queued + delivered + returned conservation law, no true
   return reason when a target ended, was deleted or refused, no pair FIFO
   or report ordering, and each delivery prepares a fresh `agentmsg_` id,
   so a retry after a crash is not deduplicated (O7, O8).
5. Wait-for acyclicity exists only across durable tasks in
   `src/engine/storage/src/harness/scheduler/execution.rs` (for joins on
   owned tasks); there is no wait-for graph across agents, loops and
   workflows, no rule that a delivered message ends a wait on its sender,
   and no rule that a blocked unit counts under no limit or re-admits ahead
   of later arrivals (O9).
6. Wait exits and stalls are covered only in their own areas (wait,
   wait-any, job_wait and child watch laws): there is no general rule that
   an accepted wait needs a live target or deadline across agents and
   loops, no stall bound for arbitrary running units, and no rule exempting
   queued or waiting units from stalls (O10).
7. Stop covers its own scopes (agent-tree cancel/fail, task and child
   abort) but there is no single stop contract over every unit kind bounded
   by subtree size, nor the linked returns of undelivered messages and ends
   of waits on the stopped subtree (O11).
8. Control routes (Kill, Abort, GetState) and watches skip the worker
   in-flight permit, but when the worker command channel is full they wait
   on `cmd_tx.send` until timeout rather than answering in step; there is
   no scheduler status command or law that saturated control is answered
   in its step without a slot or queue place (O12).
9. A lagging reader loses events: the 4096 broadcast ring drops lagged
   events and only logs them (`src/runtime/daemon/src/supervisor/clients.rs`),
   the targeted queue drops with a logged flag
   (`src/runtime/daemon/src/supervisor/subscribers.rs`), and a resume
   cursor before the end answers `event_replay_not_available`
   (`src/runtime/daemon/src/protocol.rs`); there is no gap marker with its
   range and no record backfill (O13).
10. After a restart, the durable task scheduler resumes checkpoints and
    outcomes and the worker assignment queue `eukhe.workers` is durable,
    and the supervisor adopts persisted workers and revives by busy
    evidence, but provider admission queues are in memory, no law states
    that scheduler state/order is rebuilt without loss or double counting,
    and clients cannot read why a waiting unit waits, its place, or the
    holders of a full limit (O14).

## 4. Proposed laws (requirement laws only)

All are stated over steppers whose events an adversary orders (arrive,
end, cancel, crash of a holder, wait, stop, tick), as
`verification/laws/admission.bend` does.

|Req|Law|States|Rejects|
|---|---|---|---|
|O1|`sched_admit_iff_eligible`|A unit is admitted in a step exactly when it is eligible and the order of O4 and O5 picks it among the eligible units.|A check of the provider's limit only.|
|O1|`sched_batch_whole`|A batch is admitted whole, queued whole, or refused whole with the state unchanged.|Half a batch running.|
|O1|`sched_refusal_exact`|A refusal is among the outputs of the step of its offer, the queue it names is at its bound and the limit it names has no room, and the state is unchanged.|"Queue full" a tick later; a refusal that names a limit with room.|
|O2|`sched_counted_within_limits`|In every reachable state, for every scope, the units that count are at most its limit, and the trees' counts sum to at most the daemon's.|A crash that leaks a slot; a preemption counted twice.|
|O2|`sched_end_uncounts_once`|The end, stop or crash of a running unit lowers the count of exactly the scopes on its path by one; the end of a unit that already ended changes nothing.|An end that marks the unit and frees nothing; a stop and a natural end both releasing.|
|O3|`queue_within_bound`|In every reachable state each queue holds at most its bound.|A wake path that pushes without the check.|
|O3|`queue_below_bound_queues`|An offer that cannot be served at once while its queue is below the bound is queued; at the bound the queue's declared mode is applied: a refusal, or a held sender that is served, in order, when room appears.|A scheduler that refuses whatever it cannot start, so fairness has nothing to order.|
|O3|`queue_fates_conserved`|In every reachable state each offered unit is exactly one of waiting, running, ended, withdrawn or refused: offered = waiting + running + ended + withdrawn + refused.|Drop the oldest on overflow; a cancelled unit that vanishes.|
|O4|`fair_bounded_bypass`|An eligible unit is passed by at most a bound of admissions of its own class from other trees (one per other tree for equal weights) before it is admitted, whatever the others enqueue.|One FIFO across trees; shortest queue first.|
|O4|`fair_tree_fifo`|Two units of one tree and class that need the same limits are admitted in arrival order.|A retry that jumps the queue.|
|O4|`fair_share`|Over any run of k admissions of one class during which every tree has an eligible unit of that class, each tree gets at least its weighted share of k, less one.|Round robin that restarts at the first tree after each release.|
|O5|`prio_interactive_first`|A background unit is admitted in a step where an interactive unit of its scope is eligible only when it is the oldest eligible background unit there and the bound of interactive admissions was made since the last such step.|Background admitted by arrival order; fifty aged background units admitted in a row.|
|O5|`prio_background_bounded`|The oldest eligible background unit of a scope is passed by at most the bound of interactive admissions.|Strict priority (today's rule on a capped provider).|
|O6|`sched_work_conserving`|After every step no waiting unit is eligible; this carries `admission_no_lost_wakeup` to every scope.|A release that wakes only its own tree.|
|O7|`mail_conserved`|In every reachable state, crashes included: accepted = queued + delivered + returned, and each accepted id is in exactly one of them.|A full mailbox that discards; a target's end that forgets its queue.|
|O7|`mail_idle_delivers`|In the step a target becomes idle with messages queued, its oldest is delivered; a message accepted for a parked target wakes it (the kin landing rule; `kin_land_table_example` is an anchor, not a law).|A mailbox that queues and never delivers.|
|O7|`mail_return_reason_true`|A message is returned exactly when it was accepted, not yet delivered, and its target ended, was deleted or refused it; the reason it carries is that one.|Silent success on a dead agent; every return labelled "ended"; a message returned while its target could take it.|
|O8|`mail_delivered_once`|No id is delivered twice, for any order of redeliveries and crashes.|At-least-once retry without the id check.|
|O8|`mail_pair_fifo`|For one sender and one target, delivery order is acceptance order, and a report is delivered after every message its sender had accepted before it.|A report on a fast path past queued messages.|
|O9|`waitfor_edges_exact`|An accepted wait adds exactly its edge to the relation, and an ended wait removes exactly its edge.|An add that keeps the graph unchanged, so nothing is ever a cycle.|
|O9|`waitfor_stays_acyclic`|In every reachable state the wait-for relation has no cycle; a wait that would close one is refused, and the path it returns is a cycle of the relation with that wait added.|A check of direct cycles only (a waits b, b waits a) missing three agents.|
|O9|`waitfor_message_ends_wait`|A message delivered to an agent that waits on its sender ends that wait with the message.|A question queued behind the wait it could answer.|
|O9|`sched_counts_all_or_none`|No unit counts under one limit of its path while it waits for room under another.|Take the tree's slot, then wait for the provider's.|
|O9|`wait_lends_slots`|A unit blocked in a wait counts under no limit; when its wait ends it is admitted before every unit of its tree and class that arrived after it began to wait.|A parent that holds its tree's last slot while it waits on a child queued for that slot.|
|O10|`wait_has_exit`|A wait is accepted only with a running target or a deadline; with neither it is refused (carries `wait_any_refuses_idle` to agents and loops).|A wait on a child that already reported.|
|O10|`wait_ends_with_target`|In the step the last thing a wait watches ends or dies, the wait ends with that reason.|A wait on a crashed child that never returns.|
|O10|`stall_ends_only_running`|A running unit that records no act for its stall bound is ended and stops counting; no unit is ended as stalled while it waits in a queue or in a wait.|A stalled child that keeps its slot; a queued unit killed for making no progress.|
|O11|`stop_exact`|A stop ends exactly the units of the stopped agent's subtree; outside it the only changes are admissions into the freed room, returns of its undelivered messages, and ends of waits on its agents.|A stop that aborts siblings spawned in the same batch.|
|O11|`stop_is_bounded`|After a stop, within as many steps as the subtree has units, none of them runs or counts.|A stop that waits for each child's next model reply.|
|O12|`control_answers_in_step`|In every reachable state, full queues included, a status request is answered in its step with that state's limits, counts and waiting units, and a stop has the effect of `stop_exact`; neither changes a count or a queue length by itself.|Status sent through the saturated worker queue; a constant "busy".|
|O13|`stream_tiles`|What a reader receives, events and gaps together, covers every sequence number exactly once, in order.|A drop with no marker; a gap that overlaps delivered events.|
|O13|`stream_no_gap_within_ring`|A reader that never lags by more than the ring holds receives every event and no gap.|Gaps for everyone as soon as one reader lags.|
|O13|`stream_readers_independent`|A reader's frames are the same for every behaviour of the other readers, and the writer's step is the same for every reader state.|A shared cursor; a full reader buffer that blocks the publish.|
|O13|`stream_gap_fill_exact`|Reading a gap back from the record gives exactly the events of its range.|A resync that restarts from the present.|
|O14|`sched_rebuild_same`|The state rebuilt from the durable facts after a crash equals the state before it with the dead holders ended and the admissions that follow made: the same queues in the same order.|A rebuild in directory order.|
|O14|`sched_status_exact`|For each waiting unit, the limit the status names has no room, the place is the unit's place in the order of O4 and O5, and the holders are exactly the units that count under that limit.|A status that names a limit with room, or yesterday's place.|

Already proven and reused: the provider admission laws in
`verification/laws/admission.bend` (the provider scope), the `rlm_query`
laws (R3), the `kin` relation laws (A3; the landing table is the anchor
`kin_land_table_example`, not a law), the child report laws in
`verification/laws/child/model.bend` and `verification/laws/child/run.bend`,
`task_life` laws (D3), the wait and wait-any laws (D4), and the
worker-queue plan laws in `verification/laws/worker_queue.bend`. The
agent-tree pillar T1..T16 replaces retired R1.

## 5. Core sketch

waive L11-phantom: planned files; the orchestration pillar is spec-only
(`verification/spec/PILLARS.md`) and none of its Bend files is built yet.
Planned files: `verification/bend/sched.bend` (a stepper),
`verification/bend/mailbox.bend` (a stepper),
`verification/bend/waitfor.bend` (plain calls),
`verification/bend/stream.bend` (a stepper):

```
type Scope:  Daemon | Tree{root} | Provider{id}
type Unit:   Unit{id, tree, class, needs: List<Scope>}
type Op:     Arrive{batch} | End{id} | Cancel{id} | Crash{id} | Block{id} | Unblock{id} | Stop{agent} | Status | Tick
sched.step(state, op) -> (state, List<Out>)       # Admit{id} | Queue{id} | Refuse{id, queue, limit} | Preempt{id} | State{..}

type Mail:   Mail{id, from, to, seq}
mailbox.step(state, ev) -> (state, List<Out>)     # Accept Hold Deliver Return{reason} Wake; ev: Send Busy Idle End Delete Crash

waitfor.add(graph, a, b) -> Ok{graph} | Cycle{path}
waitfor.end(graph, a, b) -> graph
stream.step(ring, ev) -> (ring, List<Frame>)      # Event{seq} | Gap{from, to}; one cursor per reader
```

The scheduler is the admission controller made hierarchical: the provider
scope keeps today's rules and laws; a tree scope and a daemon scope sit
above it. Among the eligible units it picks by one order: the oldest
eligible background unit when its turn has come (O5), else interactive
units by weighted round robin over trees, else background units the same
way; FIFO inside a tree among units that need the same limits. A unit is
counted under all its limits in one step or none, and a blocked unit is
not counted (O9). The family cap, the workflow semaphore and the query cap
become limits of this one scheduler, so one law covers them. The mailbox
carries kin's rule, the child's report and the session inbox under one
bound and one id space; exactly-once delivery is shared with the
exactly-once pillar (one id, one dedup rule). Rust keeps IO only:
processes, sockets, timers; the constants of
`src/runtime/daemon/src/transport/backpressure.rs` become the bounds the
core is opened with.

Shared with other pillars: a budget (budgets pillar) refuses before a limit
does, and the refusal order is one law; a loop iteration (loop pillar) is a
unit; a gap is filled from the record
(`verification/spec/record/SPEC.md`); limits per principal come from the
capability set (`verification/spec/security/SPEC.md`).

## 6. Planned surface (not built)

- Daemon and SDK: `sched_status {scope}` (limits, running, queued, for each
  waiting unit its reason and place), `sched_set_limit`, events `unit_queued`,
  `unit_admitted`, `unit_refused {limit}`, `message_returned {id, reason}`,
  `stream_gap {from, to}`; error codes `limit_full`, `queue_full`,
  `wait_cycle`; settings `limits.daemon.agents`, `limits.tree.agents`,
  `limits.tree.weight`, the queue bounds.
- CLI and TUI: `eukhe ps` (every tree, what runs, what waits and why),
  `eukhe limits`, the agents view shows "waiting: tree limit 8/8, place 3".

## 7. Tests (with the implementation)

One per requirement, through the entries. Crash and restart: kill a worker
that holds slots (they free), kill the daemon with queues full (order kept,
nothing twice), kill a target between accept and deliver (delivered once
after restart). Load: a thousand queued units over ten trees, each tree's
first unit starts within the bound; a flooding tree does not delay another
tree's interactive turn. Real `claude-haiku-5-5` runs: two roots, one
spawning to its cap, the other still answers within its usual time; a
parent that waits on a child while the child asks it a question gets the
question, not a hang.

## 8. Trust

Proven today in other pillars: the provider admission laws in
`verification/laws/admission.bend`, the `rlm_query` laws, the `kin`
relation laws, the child report laws, `task_life`, the wait/wait-any laws
and the worker-queue plan laws. None of this pillar's proposed laws in
section 4 exists, so fairness, cross-scope bounds, mailbox conservation,
cross-agent acyclicity, stop bounds and stream tiling are unproven.
Trusted: the operating system's process and socket behaviour, timers.
Tested, not proven: the Rust task wait-cycle check in
`src/engine/storage/src/harness/scheduler/execution.rs`, the daemon
back-pressure constants and control routing in
`src/runtime/daemon/src/transport/backpressure.rs` and
`src/runtime/daemon/src/supervisor/routing.rs`, and that Rust sends every
event to any future stepper (a missed release shows as a leak in the load
tests); memory per agent, wall-clock bounds.

## 9. Open questions for the user

1. Who is the tenant? The root session (assumed), the user or client that
   owns several roots, or a loop? Do weights come from budgets?
2. Interactive and background: strict priority as today (background may
   wait without bound on a capped provider), or a bounded wait for
   background (assumed in O5)? What bound?
3. At a full queue: refuse at once (today: `worker_overloaded`,
   `providerMaxQueued`) or hold the sender? Assumed: units wait up to the
   bound and are then refused; client commands are refused at their
   in-flight bound; agent-to-agent messages hold the sender. Agree?
4. Daemon-wide limits: how many running agents per machine by default? A
   unit blocked in a wait does not count (O9), so the live processes can
   exceed the limit: should a second, hard cap on live agents refuse a
   spawn outright (assumed: yes, a refusal, never a queue)?
5. A wait that would close a cycle: refuse it with the cycle (assumed), or
   allow it and break it after a timeout?
6. Who may message whom? Family messages are parent and children only,
   while the current tree also has direct peer sends
   (`agent_message.send_peer`) and a children-only `target="all"` in
   `src/engine/src/orchestration/agent_messaging.rs`; should peers and
   broadcast be admitted, and under what kin rule? It changes the wait-for
   graph and the mailbox bounds.
7. Scale target: hundreds, thousands, or more agents on one daemon? One
   machine only (assumed), or several daemons sharing limits?
8. A reader that lags: drop, mark the gap and let it read back (assumed),
   or disconnect it?
9. May an interactive unit preempt a running background agent (pause it at
   its next boundary), beyond today's preemption of compactor requests?
10. Should the provider's admission laws be kept as they are under the new
    scheduler (assumed), or restated as one instance of it?

## 10. Current coverage

|Id|State|Evidence|
|---|---|---|
|O1|partial|`verification/laws/admission.bend`, `verification/bend/admission.bend`, `verification/laws/agent_tree.bend`, `verification/laws/worker_queue.bend`, `src/engine/src/session/admission.rs`, `src/runtime/daemon/src/models/provider_admission.rs`|
|O2|partial|`verification/laws/admission.bend`, `src/engine/src/session/admission.rs`, `src/runtime/daemon/src/models/provider_admission.rs`|
|O3|partial|`verification/laws/admission.bend`, `src/engine/src/orchestration/children/worker_queue.rs`, `src/runtime/daemon/src/transport/agent_message_delivery.rs`, `src/runtime/daemon/src/transport/backpressure.rs`|
|O4|partial|`verification/laws/admission.bend`, `src/engine/src/session/admission.rs`|
|O5|partial|`verification/laws/admission.bend`, `verification/bend/admission.bend`, `src/engine/src/session/admission.rs`, `src/runtime/daemon/src/models/provider_admission.rs`|
|O6|partial|`verification/laws/admission.bend`, `verification/laws/worker_queue.bend`, `src/engine/src/session/admission.rs`, `src/engine/src/orchestration/children/worker_queue.rs`|
|O7|partial|`verification/laws/kin.bend`, `verification/laws/child/model.bend`, `verification/laws/child/run.bend`, `src/runtime/daemon/src/transport/agent_message_delivery.rs`, `src/runtime/daemon/src/agent_message_ingest.rs`|
|O8|partial|`verification/laws/child/model.bend`, `verification/laws/child/run.bend`, `src/engine/src/orchestration/agent_messaging.rs`, `src/runtime/daemon/src/transport/agent_message_delivery.rs`|
|O9|partial|`src/engine/storage/src/harness/scheduler/execution.rs`, `verification/laws/task_life.bend`, `verification/spec/durable/task_life.bend`|
|O10|partial|`verification/laws/wait.bend`, `verification/laws/wait_any.bend`, `verification/laws/job_wait.bend`, `verification/laws/child/model.bend`, `verification/spec/durable/wait_any.bend`|
|O11|partial|`verification/laws/agent_tree.bend`, `verification/laws/task_life.bend`, `verification/laws/child/run.bend`, `src/engine/storage/src/harness/scheduler/execution.rs`|
|O12|partial|`src/runtime/daemon/src/supervisor/routing.rs`, `src/runtime/daemon/src/transport/backpressure.rs`, `src/runtime/daemon/src/supervisor/routing_route_class_tests_tests.rs`|
|O13|partial|`src/runtime/daemon/src/transport/backpressure.rs`, `src/runtime/daemon/src/supervisor/clients.rs`, `src/runtime/daemon/src/supervisor/subscribers.rs`, `src/runtime/daemon/src/protocol.rs`, `src/runtime/daemon/src/worker/connection.rs`|
|O14|partial|`verification/laws/task_life.bend`, `verification/spec/durable/task_life.bend`, `src/engine/src/orchestration/children/worker_queue.rs`, `src/runtime/daemon/src/supervisor/adoption.rs`, `src/runtime/daemon/src/supervisor/revival_gate.rs`, `src/runtime/daemon/src/supervisor/restart_budget.rs`|

Remaining work: build the unified daemon/tree/provider scheduler with finite
per-scope limits, bounded per-tree queues with declared modes, weighted-fair
ordering between trees and bounded background turns (`O1`, `O2`, `O3`,
`O4`, `O5`, `O6`); carry one bounded mailbox over kin, peer and report
traffic with message ids, exactly-once delivery, true returns and
crash-safe order (`O7`, `O8`). Add one wait-for graph over agents, loops,
workflows and tasks with cycle refusal and message-ends-wait, an exit/stall
rule for every wait, one subtree-sized stop over all unit kinds, and
in-step control/status even when saturated (`O9`, `O10`, `O11`, `O12`).
Mark and backfill reader gaps from the record, and persist/rebuild
scheduler queues and expose the true reason, place and holders for each
waiting unit (`O13`, `O14`).
