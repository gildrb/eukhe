# worker_queue (spec): the durable worker assignment queue of a conversation,
# restated without the Rust code
# (crates/eukhe-core/src/durable/children/worker_queue.rs). The laws of area
# worker_queue (laws/worker_queue.bend) state WQ1-WQ7 of the assignment
# policy with the helpers below. A spec: the shipped Rust code never calls it.
#
# WQ1: an Assign of Any names an available slot.
# WQ2: Any does not Wait (Waiting{}) when some slot is available.
# WQ3: Any Spawns exactly on an empty slot list.
# WQ4: a Named Assign names the requested worker and it is available.
# WQ5: a Named Wait (Waiting{}) has some matching slot and none matching is
#      available.
# WQ6: a Named Spawn has no slot of that name.
# WQ7: Fresh always Spawns.
#
# A slot's `targeted` count records how many queued assignments target that
# worker. It is carried for a least-targeted choice; Any in this model picks
# the first available slot in list order, so no fairness law is stated here.

import Base

# What a queued assignment asks for
type Target is Data:
  Any{}
  Fresh{}
  Named{name: Nat}

# One worker slot
type Slot is Data:
  Slot{name: Nat, available: Bool, targeted: Nat}

# What the queue decides about one assignment
type Plan is Data:
  Assign{name: Nat}
  Spawn{}
  Waiting{}

# The first available slot of a non-empty list; none free: Waiting
def any.go(slots: List<&2, Slot>) -> Plan:
  match slots:
    case Nil{}:
      Waiting{}
    case Con{s, rest}:
      match s:
        case Slot{name, available, targeted}:
          match available:
            case True{}:
              Assign{name}
            case False{}:
              any.go(rest)

# An assignment for any worker: an available slot, else a fresh worker when
# no slot exists, else Waiting
def any(slots: List<&2, Slot>) -> Plan:
  match slots:
    case Nil{}:
      Spawn{}
    case Con{s, rest}:
      any.go(Con{s, rest})

# A matching scan step: same says slot_name equals name, later the scan of
# the rest with its seen flag updated
def named.at(same: Bool, available: Bool, slot_name: Nat, later: Plan) -> Plan:
  match same:
    case True{}:
      match available:
        case True{}:
          Assign{slot_name}
        case False{}:
          later
    case False{}:
      later

# A matching scan after a matching busy slot has been seen
def named.go(+name: Nat, slots: List<&2, Slot>, +seen: Bool) -> Plan:
  match slots:
    case Nil{}:
      match seen:
        case True{}:
          Waiting{}
        case False{}:
          Spawn{}
    case Con{s, rest}:
      match s:
        case Slot{+slot_name, available, targeted}:
          +same = Nat.is_eq(slot_name, name)
          named.at(same, available, slot_name, named.go(name, rest, Bool.or(same, seen)))

# An assignment for the worker `name`: a matching available slot, else Waiting
# when a matching slot is busy, else a fresh worker when no matching slot
# exists
def named(name: Nat, slots: List<&2, Slot>) -> Plan:
  named.go(name, slots, False{})

# One assignment's plan
def plan(target: Target, slots: List<&2, Slot>) -> Plan:
  match target:
    case Any{}:
      any(slots)
    case Fresh{}:
      Spawn{}
    case Named{name}:
      named(name, slots)
