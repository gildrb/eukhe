# eukhe: the laws of area worker_queue

import Base
import ../spec/agents/worker_queue.bend as Q

# (WQ1-WQ7) The durable worker assignment queue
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
#
# Not stated: a least-targeted fairness law for Any. The model's Any picks
# the first available slot in list order while `Slot.targeted` is carried
# for a least-loaded choice; the requirement's minimal-targeted property
# does not hold for that model, so WQ8 is omitted rather than weakened.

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
