# worker_queue (spec): the durable worker assignment queue of a conversation,
# restated without the Rust code
# (crates/eukhe-core/src/durable/children/worker_queue.rs). The laws of area
# worker_queue (laws/worker_queue.bend) state WQ1-WQ8 of the assignment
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
# WQ8: an Assign of Any names an available slot with the smallest targeted
#      count among available slots (the model keeps the earlier slot on a
#      tie; tie order is not part of WQ8).
#
# A slot's `targeted` count records how many queued assignments target that
# worker. Any chooses the available slot with the smallest targeted count
# (WQ8); ties are allowed to go either way, though this model keeps the
# earlier slot.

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

# What an Any scan found: no available slot, or the available slot with the
# least targeted count so far (earlier slot on a tie)
type Pick is Data:
  NoPick{}
  Picked{name: Nat, targeted: Nat}

# The winner of the head candidate and the tail pick: head_le says the
# head's targeted count is at most the tail pick's count
def any.pick(name: Nat, targeted: Nat, rest_name: Nat, rest_targeted: Nat, head_le: Bool) -> Pick:
  match head_le:
    case True{}:
      Picked{name, targeted}
    case False{}:
      Picked{rest_name, rest_targeted}

# The better of head candidate `name`/`targeted` and the pick of the tail:
# the head wins ties because it comes earlier in list order
def any.keep(+name: Nat, +targeted: Nat, pick: Pick) -> Pick:
  match pick:
    case NoPick{}:
      Picked{name, targeted}
    case Picked{rest_name, +rest_targeted}:
      any.pick(name, targeted, rest_name, rest_targeted, Nat.is_le(targeted, rest_targeted))

# Scan the slots: None when no slot is available, else the available slot
# with the least targeted count (earlier slot on a tie)
def any.go(slots: List<&2, Slot>) -> Pick:
  match slots:
    case Nil{}:
      NoPick{}
    case Con{s, rest}:
      match s:
        case Slot{name, available, targeted}:
          match available:
            case True{}:
              any.keep(name, targeted, any.go(rest))
            case False{}:
              any.go(rest)

# Turn an Any scan result into a plan
def any.plan(pick: Pick) -> Plan:
  match pick:
    case NoPick{}:
      Waiting{}
    case Picked{name, targeted}:
      Assign{name}

# An assignment for any worker: the available slot with the least targeted
# count (earlier slot on a tie), else a fresh worker when no slot exists,
# else Waiting
def any(slots: List<&2, Slot>) -> Plan:
  match slots:
    case Nil{}:
      Spawn{}
    case Con{s, rest}:
      any.plan(any.go(Con{s, rest}))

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

# What a started assignment does to the slots: Assign occupies its worker
# (live worker names are distinct), Spawn adds a busy slot (a worker that has
# not started yet), Waiting changes nothing.

def occupy.at(same: Bool, +slot_name: Nat, available: Bool, +targeted: Nat, later: List<&2, Slot>) -> List<&2, Slot>:
  match same:
    case True{}:
      Con{Slot{slot_name, False{}, targeted}, later}
    case False{}:
      Con{Slot{slot_name, available, targeted}, later}

def occupy.go(+n: Nat, slots: List<&2, Slot>) -> List<&2, Slot>:
  match slots:
    case Nil{}:
      Nil{}
    case Con{s, +rest}:
      match s:
        case Slot{+slot_name, available, +targeted}:
          occupy.at(Nat.is_eq(slot_name, n), slot_name, available, targeted, occupy.go(n, rest))

# Mark every slot named n unavailable
def occupy(+n: Nat, slots: List<&2, Slot>) -> List<&2, Slot>:
  occupy.go(n, slots)

# A fresh worker slot, not available yet, in front
def spawned(+slots: List<&2, Slot>) -> List<&2, Slot>:
  Con{Slot{0n, False{}, 0n}, slots}

def apply(plan: Plan, slots: List<&2, Slot>) -> List<&2, Slot>:
  match plan:
    case Assign{name}:
      occupy(name, slots)
    case Spawn{}:
      spawned(slots)
    case Waiting{}:
      slots
