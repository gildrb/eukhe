import Base

type Target is Data:
  Any{}
  Fresh{}
  Named{name: Nat}

type Slot is Data:
  Slot{name: Nat, available: Bool, targeted: Nat}

type Plan is Data:
  Assign{name: Nat}
  Spawn{}
  Waiting{}

type Pick is Data:
  NoPick{}
  Picked{name: Nat, targeted: Nat}

def any.pick(name: Nat, targeted: Nat, rest_name: Nat, rest_targeted: Nat, head_le: Bool) -> Pick:
  match head_le:
    case True{}:
      Picked{name, targeted}
    case False{}:
      Picked{rest_name, rest_targeted}

def any.keep(+name: Nat, +targeted: Nat, pick: Pick) -> Pick:
  match pick:
    case NoPick{}:
      Picked{name, targeted}
    case Picked{rest_name, +rest_targeted}:
      any.pick(name, targeted, rest_name, rest_targeted, Nat.is_le(targeted, rest_targeted))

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

def any.plan(pick: Pick) -> Plan:
  match pick:
    case NoPick{}:
      Waiting{}
    case Picked{name, targeted}:
      Assign{name}

def any(slots: List<&2, Slot>) -> Plan:
  match slots:
    case Nil{}:
      Spawn{}
    case Con{s, rest}:
      any.plan(any.go(Con{s, rest}))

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

def named(name: Nat, slots: List<&2, Slot>) -> Plan:
  named.go(name, slots, False{})

def plan(target: Target, slots: List<&2, Slot>) -> Plan:
  match target:
    case Any{}:
      any(slots)
    case Fresh{}:
      Spawn{}
    case Named{name}:
      named(name, slots)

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

def occupy(+n: Nat, slots: List<&2, Slot>) -> List<&2, Slot>:
  occupy.go(n, slots)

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
