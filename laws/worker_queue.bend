import Base
import ../spec/agents/worker_queue.bend as Q

def named_slot(+n: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          Bool.or(Nat.is_eq(slot_name, n), named_slot(n, rest))

def available_named(+n: Nat, slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          Bool.or(Bool.and(Nat.is_eq(slot_name, n), available), available_named(n, rest))

def has_available(slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      False{}
    case Con{s, rest}:
      match s:
        case Q.Slot{name, available, targeted}:
          Bool.or(available, has_available(rest))

def empty_slots(slots: List<&2, Q.Slot>) -> Bool:
  match slots:
    case Nil{}:
      True{}
    case Con{s, rest}:
      False{}

def waits_when_all_busy(+slots: List<&2, Q.Slot>) -> Bool:
  Bool.and(Bool.not(has_available(slots)), Bool.not(empty_slots(slots)))

def is_waiting(p: Q.Plan) -> Bool:
  match p:
    case Q.Assign{name}:
      False{}
    case Q.Spawn{}:
      False{}
    case Q.Waiting{}:
      True{}

def is_spawn(p: Q.Plan) -> Bool:
  match p:
    case Q.Assign{name}:
      False{}
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      False{}

def assign_names_available(p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{name}:
      available_named(name, slots)
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

def named_assign_ok(+n: Nat, p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      Bool.and(Nat.is_eq(worker, n), available_named(n, slots))
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

def named_wait_ok(+n: Nat, p: Q.Plan, +slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      True{}
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      Bool.and(named_slot(n, slots), Bool.not(available_named(n, slots)))

def named_spawn_ok(n: Nat, p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      True{}
    case Q.Spawn{}:
      Bool.not(named_slot(n, slots))
    case Q.Waiting{}:
      True{}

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

def any_least_targeted_ok(p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{name}:
      min_named_available(name, slots)
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      True{}

def waiting_stays_at(target: Q.Target, +slots: List<&2, Q.Slot>, other: List<&2, Q.Slot>) -> Bool:
  match target:
    case Q.Any{}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Any{}, slots))), is_waiting(Q.plan(Q.Any{}, other)))
    case Q.Fresh{}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Fresh{}, slots))), is_waiting(Q.plan(Q.Fresh{}, other)))
    case Q.Named{+name}:
      Bool.or(Bool.not(is_waiting(Q.plan(Q.Named{name}, slots))), is_waiting(Q.plan(Q.Named{name}, other)))

def occupy_leaves_none(+name: Nat, +slots: List<&2, Q.Slot>) -> Bool:
  Bool.not(available_named(name, Q.occupy(name, slots)))

def waiting_stays_occupy(+name: Nat, target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.occupy(name, slots))

def waiting_stays_spawn(target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.spawned(slots))

def waiting_stays_apply(plan: Q.Plan, target: Q.Target, +slots: List<&2, Q.Slot>) -> Bool:
  waiting_stays_at(target, slots, Q.apply(plan, slots))

law worker_queue_occupy_worker_unavailable:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {occupy_leaves_none(name, slots) == True{} : Bool}

law worker_queue_waiting_stays_under_occupy:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  for target: Q.Target
  {waiting_stays_occupy(name, target, slots) == True{} : Bool}

law worker_queue_waiting_stays_under_spawn:
  for +slots: List<&2, Q.Slot>
  for target: Q.Target
  {waiting_stays_spawn(target, slots) == True{} : Bool}

law worker_queue_apply_preserves_waiting:
  for +slots: List<&2, Q.Slot>
  for target: Q.Target
  for plan: Q.Plan
  {waiting_stays_apply(plan, target, slots) == True{} : Bool}

law worker_queue_any_assign_available:
  for +slots: List<&2, Q.Slot>
  {assign_names_available(Q.plan(Q.Any{}, slots), slots) == True{} : Bool}

law worker_queue_any_never_waits_when_free:
  for +slots: List<&2, Q.Slot>
  {is_waiting(Q.plan(Q.Any{}, slots)) == waits_when_all_busy(slots) : Bool}

law worker_queue_any_spawns_iff_empty:
  for +slots: List<&2, Q.Slot>
  {is_spawn(Q.plan(Q.Any{}, slots)) == empty_slots(slots) : Bool}

law worker_queue_named_assign_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_assign_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

law worker_queue_named_waiting_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_wait_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

law worker_queue_named_spawn_ok:
  for +slots: List<&2, Q.Slot>
  for name: Nat
  {named_spawn_ok(name, Q.plan(Q.Named{name}, slots), slots) == True{} : Bool}

law worker_queue_fresh_always_spawns:
  for +slots: List<&2, Q.Slot>
  {Q.plan(Q.Fresh{}, slots) == Q.Spawn{} : Q.Plan}

law worker_queue_any_least_targeted:
  for +slots: List<&2, Q.Slot>
  {any_least_targeted_ok(Q.plan(Q.Any{}, slots), slots) == True{} : Bool}
