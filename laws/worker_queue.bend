# eukhe: the laws of area worker_queue

import Base
import ../spec/agents/worker_queue.bend as Q

# (WQ1-WQ8) The durable worker assignment queue
# ---------------------------------------------
# spec/agents/worker_queue.bend: the plan of one accepted assignment,
# against the durable queue's live worker slots of
# crates/eukhe-core/src/durable/children/worker_queue.rs (`plan_item` and
# `pick_available_worker`). Every input is free: any list of slots with any
# names, availability and targeted counts, and any requested worker name.
#
# R1 (WQ1): an Assign of Any names a slot that is available.
# R2 (WQ2): Any never Waits when some slot is available.
# R3 (WQ3): Any Spawns exactly on an empty slot list.
# R4 (WQ4): a Named Assign names the requested worker and it is available.
# R5 (WQ5): a Named Wait has some matching slot and none matching is
#     available.
# R6 (WQ6): a Named Spawn has no slot of that name.
# R7 (WQ7): Fresh always Spawns.
# R8 (WQ8): an Assign of Any names an available slot with the smallest
#     targeted count among available slots (ties allowed).

# Spec helpers
# ------------

# a slot of the list has the name n
def named_slot(+n: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          Bool.or(Nat.is_eq(slot_name, n), named_slot(n, rest))

# some slot named n is available
def available_named(+n: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          Bool.or(Bool.and(Nat.is_eq(slot_name, n), available), available_named(n, rest))

# some slot is available
def has_available(slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{name, available, targeted}:
          Bool.or(available, has_available(rest))

# the slot list is empty
def empty_slots(slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      True{}
    case Con{s, rest}:
      False{}

# R2: an Any plan waits exactly when the slot list is non-empty and no slot
# is available
def waits_when_all_busy(+slots: List<&2, Q.Slot>) -> Bool:
  Bool.and(Bool.not(has_available(slots)), Bool.not(empty_slots(slots)))

# a plan is Waiting
def is_waiting(p: Q.Plan) -> Bool:
  match p:
    case Q.Assign{name}:
      False{}
    case Q.Spawn{}:
      False{}
    case Q.Waiting{}:
      True{}

# a plan is Spawn
def is_spawn(p: Q.Plan) -> Bool:
  match p:
    case Q.Assign{name}:
      False{}
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      False{}

# R1: a plan is an Assign naming an available slot (any other plan: true)
def assign_names_available(p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{name}:
      available_named(name, slots)
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

# R4: an Assign names the requested worker n and it is available (any
# other plan: true)
def named_assign_ok(+n: Nat, p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      Bool.and(Nat.is_eq(worker, n), available_named(n, slots))
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

# R5: a Waiting has some matching slot and none matching available (any
# other plan: true)
def named_wait_ok(+n: Nat, p: Q.Plan, +slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      True{}
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      Bool.and(named_slot(n, slots), Bool.not(available_named(n, slots)))

# R6: a Spawn has no slot of the name n (any other plan: true)
def named_spawn_ok(n: Nat, p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      True{}
    case Q.Spawn{}:
      Bool.not(named_slot(n, slots))
    case Q.Waiting{}:
      True{}

# an available slot named n has targeted count count
def has_available_named_targeted(+n: Nat, +count: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          match available:
            case False{}:
              has_available_named_targeted(n, count, rest)
            case True{}:
              Bool.or(
                Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count)),
                has_available_named_targeted(n, count, rest))

# no available slot has a targeted count less than limit
def no_available_less(+limit: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      True{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          match available:
            case False{}:
              no_available_less(limit, rest)
            case True{}:
              Bool.and(Bool.not(Nat.is_lt(targeted, limit)), no_available_less(limit, rest))

# R8: some available slot named n has a targeted count no available slot
# in the full list is below
def min_named_available.from(+n: Nat, +full: List<&2, Q.Slot>, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, available, +targeted}:
          match available:
            case False{}:
              min_named_available.from(n, full, rest)
            case True{}:
              Bool.or(
                Bool.and(Nat.is_eq(slot_name, n), no_available_less(targeted, full)),
                min_named_available.from(n, full, rest))

def min_named_available(+n: Nat, +slots: List<&2, Q.Slot>) -> Bool:
  min_named_available.from(n, slots, slots)

# R8: an Assign is the requested minimal-targeted name (any other plan:
# true)
def any_least_targeted_ok(p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{name}:
      min_named_available(name, slots)
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

# Work conservation: a started assignment never unblocks a waiting one.

# a Waiting plan at `slots` stays Waiting at `other` (any non-waiting plan
# or a waiting one at `other`: true)
def waiting_stays_at(target: Q.Target, +slots: List<&2, Q.Slot>, other: List<&2, Q.Slot>) -> Bool:
  match target:
    case Q.Any{}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Any{}, slots))), is_waiting(Q.plan(Q.Any{}, other)))
    case Q.Fresh{}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Fresh{}, slots))), is_waiting(Q.plan(Q.Fresh{}, other)))
    case Q.Named{+name}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Named{name}, slots))), is_waiting(Q.plan(Q.Named{name}, other)))

# WC1: no available slot named n remains after n is occupied (any other
# name: true)
def occupy_leaves_none(+name: Nat, +slots: List<&2, Q.Slot>) -> Bool:
  Bool.not(available_named(name, Q.occupy(name, slots)))

# WC2: occupying worker `name` leaves a waiting plan waiting
def waiting_stays_occupy(+name: Nat, target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.occupy(name, slots))

# WC3: spawning a busy worker leaves a waiting plan waiting
def waiting_stays_spawn(target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.spawned(slots))

# WC4: the effect of any started plan leaves a waiting plan waiting
def waiting_stays_apply(plan: Q.Plan, target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.apply(plan, slots))

# LAW worker_queue_occupy_worker_unavailable (WC1): occupying a worker
# leaves no available slot named n
# EXCLUDES: an occupancy that leaves a slot named n available (a no-op or
#   wrong-name occupancy, double booking worker n)
law worker_queue_occupy_worker_unavailable:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {occupy_leaves_none(name, slots) == True{} : Bool}

# LAW worker_queue_waiting_stays_under_occupy (WC2): a plan Waiting at
# the slots stays Waiting after a worker is occupied
# EXCLUDES: occupying a worker making a waiting assignment runnable (a
#   freed slot, a dropped busy slot)
law worker_queue_waiting_stays_under_occupy:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  for target: Q.Target
  {waiting_stays_occupy(name, target, slots) == True{} : Bool}

# LAW worker_queue_waiting_stays_under_spawn (WC3): a plan Waiting at the
# slots stays Waiting after a spawned (busy) worker is added
# EXCLUDES: a spawned worker making a waiting assignment runnable (added
#   available, or existing slots dropped)
law worker_queue_waiting_stays_under_spawn:
  for +slots: List<&2, Q.Slot>
  for target: Q.Target
  {waiting_stays_spawn(target, slots) == True{} : Bool}

# LAW worker_queue_apply_preserves_waiting (WC4): the slots a started plan
# leaves keep every Waiting assignment Waiting
# EXCLUDES: a plan effect that makes a waiting assignment runnable, and a
#   Waiting branch that alters the slots
law worker_queue_apply_preserves_waiting:
  for +slots: List<&2, Q.Slot>
  for target: Q.Target
  for plan: Q.Plan
  {waiting_stays_apply(plan, target, slots) == True{} : Bool}

# Laws
# ----

# LAW worker_queue_any_assign_available (WQ1): an Any plan that is an
# Assign names a slot that is available
# EXCLUDES: assigning a busy worker, assigning a slot name absent from the
#   list
law worker_queue_any_assign_available:
  for +slots: List<&2, Q.Slot>
  {assign_names_available(Q.plan(Q.Any{}, slots), slots) == True{} : Bool}

# LAW worker_queue_any_never_waits_when_free (WQ2): an Any plan Waits
# exactly when the slot list is non-empty and no slot is available
# EXCLUDES: waiting while a worker is free, failing to wait when every
#   slot is busy
law worker_queue_any_never_waits_when_free:
  for +slots: List<&2, Q.Slot>
  {is_waiting(Q.plan(Q.Any{}, slots)) == waits_when_all_busy(slots) : Bool}

# LAW worker_queue_any_spawns_iff_empty (WQ3): Any Spawns on an empty slot
# list and never Spawns on a non-empty list
# EXCLUDES: spawning on a non-empty list, waiting or assigning on an empty
#   list
law worker_queue_any_spawns_iff_empty:
  for +slots: List<&2, Q.Slot>
  {is_spawn(Q.plan(Q.Any{}, slots)) == empty_slots(slots) : Bool}

# LAW worker_queue_named_assign_ok (WQ4): a Named Assign names the
# requested worker and that worker is available
# EXCLUDES: assigning another worker, assigning a busy requested worker
law worker_queue_named_assign_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_assign_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

# LAW worker_queue_named_waiting_ok (WQ5): a Named Wait has some matching
# slot and none matching is available
# EXCLUDES: waiting when no slot has that name, waiting while a matching
#   slot is available
law worker_queue_named_waiting_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_wait_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

# LAW worker_queue_named_spawn_ok (WQ6): a Named Spawn has no slot of that
# name
# EXCLUDES: spawning when a slot has that name (busy or available)
law worker_queue_named_spawn_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_spawn_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

# LAW worker_queue_fresh_always_spawns (WQ7): Fresh always Spawns
# EXCLUDES: Fresh assigning an existing free worker or waiting
law worker_queue_fresh_always_spawns:
  for +slots: List<&2, Q.Slot>
  {Q.plan(Q.Fresh{}, slots) == Q.Spawn{} : Q.Plan}

# LAW worker_queue_any_least_targeted (WQ8): an Any Assign names an
# available slot whose targeted count is minimal among available slots
# (ties may be broken either way; the model keeps the earlier slot)
# EXCLUDES: choosing a more-loaded available worker while a less-loaded
#   one is available, assigning a slot that is not available
law worker_queue_any_least_targeted:
  for +slots: List<&2, Q.Slot>
  {any_least_targeted_ok(Q.plan(Q.Any{}, slots), slots) == True{} : Bool}
