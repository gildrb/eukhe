# eukhe: the proofs of area worker_queue
#
# PROOF: WQ1, WQ2 and WQ3 hold by induction on the slot list: an
# available head is assigned at once and an available tail keeps the
# invariant; a busy head is skipped without changing availability or
# emptiness; an empty list is Spawn. WQ7 is plan's Fresh arm. The Named
# laws follow named.go by induction on the slot list and on its seen flag,
# relating each head's match and availability to named_slot and
# available_named.

import Base
import ../../spec/agents/worker_queue.bend as Q
import ../../laws/worker_queue.bend as Laws
import ../base/logic/logic.bend as Logic

# Basic lemmas
# ------------

# a number is equal to itself
def wq.eq_refl(n: Nat) -> {Nat.is_eq(n, n) == True{} : Bool}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      wq.eq_refl(p)

# a conjunction with False on the right is False
def wq.and_false_r(a: Bool) -> {Bool.and(a, False{}) == False{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

# a conjunction with True on the right is the left side
def wq.and_true_r(a: Bool) -> {Bool.and(a, True{}) == a : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

# a busy slot at the head leaves the available names of the tail
def wq.avail_busy_head(n: Nat, slot_name: Nat, targeted: Nat, rest: List<&2, Q.Slot>)
  -> {Laws.available_named(n, Con{Q.Slot{slot_name, False{}, targeted}, rest}) == Laws.available_named(n, rest) : Bool}:
  %Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), False{}), False{}, wq.and_false_r(Nat.is_eq(slot_name, n))) : {Bool.or(_, Laws.available_named(n, rest)) == Laws.available_named(n, rest) : Bool}
  {==}

# Any: WQ1-WQ3
# ------------

# a plan assigning an available slot keeps that fact when a busy head is
# skipped
def wq.assign_busy_head(p: Q.Plan, slot_name: Nat, targeted: Nat, rest: List<&2, Q.Slot>)
  -> {Laws.assign_names_available(p, Con{Q.Slot{slot_name, False{}, targeted}, rest}) == Laws.assign_names_available(p, rest) : Bool}:
  match p:
    case Q.Assign{worker}:
      wq.avail_busy_head(worker, slot_name, targeted, rest)
    case Q.Spawn{}:
      {==}
    case Q.Waiting{}:
      {==}

# any.go, until an available slot, assigns an available slot or has none
def wq.any_go_assign(slots: List<&2, Q.Slot>)
  -> {Laws.assign_names_available(Q.any.go(slots), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+name, available, +targeted}:
          match available:
            case True{}:
              %Equal.sym(Bool, Nat.is_eq(name, name), True{}, wq.eq_refl(name)) : {Bool.or(Bool.and(_, True{}), Laws.available_named(name, rest)) == True{} : Bool}
              {==}
            case False{}:
              %Equal.sym(Bool, Laws.assign_names_available(Q.any.go(rest), Con{Q.Slot{name, False{}, targeted}, rest}), Laws.assign_names_available(Q.any.go(rest), rest), wq.assign_busy_head(Q.any.go(rest), name, targeted, rest)) : {_ == True{} : Bool}
              wq.any_go_assign(rest)

# Any assigns an available slot
def wq.any_assign(slots: List<&2, Q.Slot>)
  -> {Laws.assign_names_available(Q.any(slots), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      wq.any_go_assign(Con{s, rest})

def Laws.worker_queue_any_assign_available(slots):
  wq.any_assign(slots)

# any.go waits exactly when no slot is available
def wq.any_go_waiting(slots: List<&2, Q.Slot>)
  -> {Laws.is_waiting(Q.any.go(slots)) == Bool.not(Laws.has_available(slots)) : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      match s:
        case Q.Slot{name, available, targeted}:
          match available:
            case True{}:
              {==}
            case False{}:
              wq.any_go_waiting(rest)

# Any waits exactly when the list is non-empty and all slots are busy
def wq.any_not_waiting(slots: List<&2, Q.Slot>)
  -> {Laws.is_waiting(Q.any(slots)) == Laws.waits_when_all_busy(slots) : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{name, available, targeted}:
          match available:
            case True{}:
              {==}
            case False{}:
              %Equal.sym(Bool, Bool.and(Bool.not(Laws.has_available(rest)), True{}), Bool.not(Laws.has_available(rest)), wq.and_true_r(Bool.not(Laws.has_available(rest)))) : {Laws.is_waiting(Q.any.go(rest)) == _ : Bool}
              wq.any_go_waiting(rest)

def Laws.worker_queue_any_never_waits_when_free(slots):
  wq.any_not_waiting(slots)

# any.go never spawns
def wq.any_go_not_spawn(slots: List<&2, Q.Slot>)
  -> {Laws.is_spawn(Q.any.go(slots)) == False{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      match s:
        case Q.Slot{name, available, targeted}:
          match available:
            case True{}:
              {==}
            case False{}:
              wq.any_go_not_spawn(rest)

# Any spawns exactly on an empty slot list
def Laws.worker_queue_any_spawns_iff_empty(slots):
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      wq.any_go_not_spawn(Con{s, rest})

# WQ7: Fresh always spawns
def Laws.worker_queue_fresh_always_spawns(slots):
  {==}

# Named: WQ4
# -----------

# a head whose name matches and is available makes available_named true
def wq.avail_match_head(n: Nat, slot_name: Nat, targeted: Nat, rest: List<&2, Q.Slot>,
  h: {True{} == Nat.is_eq(slot_name, n) : Bool})
  -> {Laws.available_named(n, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}:
  %h : {Bool.or(Bool.and(_, True{}), Laws.available_named(n, rest)) == True{} : Bool}
  {==}

# a nonmatching head (Nat.is_eq slot n is False) leaves available_named
# of the tail
def wq.avail_nomatch_tail(n: Nat, slot_name: Nat, available: Bool, targeted: Nat, rest: List<&2, Q.Slot>,
  h: {False{} == Nat.is_eq(slot_name, n) : Bool})
  -> {Laws.available_named(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == Laws.available_named(n, rest) : Bool}:
  %h : {Bool.or(Bool.and(_, available), Laws.available_named(n, rest)) == Laws.available_named(n, rest) : Bool}
  {==}

# named_assign_ok is unchanged when a head does not add an available match
def wq.named_assign_lift(p: Q.Plan, +name: Nat, +slot_name: Nat, available: Bool, +targeted: Nat, +rest: List<&2, Q.Slot>,
  av: {Laws.available_named(name, Con{Q.Slot{slot_name, available, targeted}, rest}) == Laws.available_named(name, rest) : Bool})
  -> {Laws.named_assign_ok(name, p, Con{Q.Slot{slot_name, available, targeted}, rest}) == Laws.named_assign_ok(name, p, rest) : Bool}:
  match p:
    case Q.Assign{+worker}:
      Equal.cong(Bool, Bool, b => Bool.and(Nat.is_eq(worker, name), b), Laws.available_named(name, Con{Q.Slot{slot_name, available, targeted}, rest}), Laws.available_named(name, rest), av)
    case Q.Spawn{}:
      {==}
    case Q.Waiting{}:
      {==}

# one named.go scan step: match and availability decide Assign or the
# recursive scan
def wq.named_assign_step(+name: Nat, +seen: Bool, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, name) : Bool},
  +ih_seen: {Laws.named_assign_ok(name, Q.named.go(name, rest, seen), rest) == True{} : Bool},
  +ih_true: {Laws.named_assign_ok(name, Q.named.go(name, rest, True{}), rest) == True{} : Bool})
  -> {Laws.named_assign_ok(name, Q.named.at(same, available, slot_name, Q.named.go(name, rest, Bool.or(same, seen))), Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      match available:
        case True{}:
          %ev : {Bool.and(_, Laws.available_named(name, Con{Q.Slot{slot_name, True{}, targeted}, rest})) == True{} : Bool}
          wq.avail_match_head(name, slot_name, targeted, rest, ev)
        case False{}:
          +p = Q.named.go(name, rest, Bool.or(True{}, seen))
          %Equal.sym(Bool, Laws.named_assign_ok(name, p, Con{Q.Slot{slot_name, False{}, targeted}, rest}), Laws.named_assign_ok(name, p, rest), wq.named_assign_lift(p, name, slot_name, False{}, targeted, rest, wq.avail_busy_head(name, slot_name, targeted, rest))) : {_ == True{} : Bool}
          ih_true
    case False{}:
      +p = Q.named.go(name, rest, Bool.or(False{}, seen))
      %Equal.sym(Bool, Laws.named_assign_ok(name, p, Con{Q.Slot{slot_name, available, targeted}, rest}), Laws.named_assign_ok(name, p, rest), wq.named_assign_lift(p, name, slot_name, available, targeted, rest, wq.avail_nomatch_tail(name, slot_name, available, targeted, rest, ev))) : {_ == True{} : Bool}
      ih_seen

# named.go with any seen flag assigns an available slot
def wq.named_assign_go(slots: List<&2, Q.Slot>, +name: Nat, +seen: Bool)
  -> {Laws.named_assign_ok(name, Q.named.go(name, slots, seen), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      match seen:
        case True{}:
          {==}
        case False{}:
          {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, available, +targeted}:
          wq.named_assign_step(name, seen, Nat.is_eq(slot_name, name), available, slot_name, targeted, rest, {==}, wq.named_assign_go(rest, name, seen), wq.named_assign_go(rest, name, True{}))

def Laws.worker_queue_named_assign_ok(slots, name):
  wq.named_assign_go(slots, name, False{})

# Named: WQ5
# ----------

# a plan whose result can wait has no available matching slot when it waits
def wq.waiting_no_available(n: Nat, p: Q.Plan, slots: List<&2, Q.Slot>) -> Bool:
  match p:
    case Q.Assign{worker}:
      True{}
    case Q.Spawn{}:
      True{}
    case Q.Waiting{}:
      Bool.not(Laws.available_named(n, slots))

# a matching available head makes named_slot true
def wq.named_slot_match_true(n: Nat, slot_name: Nat, available: Bool, targeted: Nat, rest: List<&2, Q.Slot>,
  h: {True{} == Nat.is_eq(slot_name, n) : Bool})
  -> {Laws.named_slot(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  %h : {Bool.or(_, Laws.named_slot(n, rest)) == True{} : Bool}
  {==}

# a nonmatching head leaves named_slot of the tail
def wq.named_slot_nomatch_tail(n: Nat, slot_name: Nat, available: Bool, targeted: Nat, rest: List<&2, Q.Slot>,
  h: {False{} == Nat.is_eq(slot_name, n) : Bool})
  -> {Laws.named_slot(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == Laws.named_slot(n, rest) : Bool}:
  %h : {Bool.or(_, Laws.named_slot(n, rest)) == Laws.named_slot(n, rest) : Bool}
  {==}

# named_wait_ok is unchanged when named_slot and available_named are
def wq.named_wait_lift(p: Q.Plan, +n: Nat, full: List<&2, Q.Slot>, rest: List<&2, Q.Slot>,
  ns: {Laws.named_slot(n, full) == Laws.named_slot(n, rest) : Bool},
  av: {Laws.available_named(n, full) == Laws.available_named(n, rest) : Bool})
  -> {Laws.named_wait_ok(n, p, full) == Laws.named_wait_ok(n, p, rest) : Bool}:
  match p:
    case Q.Assign{worker}:
      {==}
    case Q.Spawn{}:
      {==}
    case Q.Waiting{}:
      Equal.trans(Bool,
        Bool.and(Laws.named_slot(n, full), Bool.not(Laws.available_named(n, full))),
        Bool.and(Laws.named_slot(n, full), Bool.not(Laws.available_named(n, rest))),
        Bool.and(Laws.named_slot(n, rest), Bool.not(Laws.available_named(n, rest))),
        Equal.cong(Bool, Bool, b => Bool.and(Laws.named_slot(n, full), Bool.not(b)), Laws.available_named(n, full), Laws.available_named(n, rest), av),
        Equal.cong(Bool, Bool, b => Bool.and(b, Bool.not(Laws.available_named(n, rest))), Laws.named_slot(n, full), Laws.named_slot(n, rest), ns))

# waiting_no_available is unchanged when available_named is
def wq.waiting_lift(p: Q.Plan, +n: Nat, full: List<&2, Q.Slot>, rest: List<&2, Q.Slot>,
  av: {Laws.available_named(n, full) == Laws.available_named(n, rest) : Bool})
  -> {wq.waiting_no_available(n, p, full) == wq.waiting_no_available(n, p, rest) : Bool}:
  match p:
    case Q.Assign{worker}:
      {==}
    case Q.Spawn{}:
      {==}
    case Q.Waiting{}:
      Equal.cong(Bool, Bool, b => Bool.not(b), Laws.available_named(n, full), Laws.available_named(n, rest), av)

# a waiting result under a matching busy head keeps named_slot true and no
# available match on the tail
def wq.named_wait_busy_lift(p: Q.Plan, +name: Nat, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +h: {True{} == Nat.is_eq(slot_name, name) : Bool},
  +no: {wq.waiting_no_available(name, p, rest) == True{} : Bool})
  -> {Laws.named_wait_ok(name, p, Con{Q.Slot{slot_name, False{}, targeted}, rest}) == True{} : Bool}:
  match p:
    case Q.Assign{worker}:
      {==}
    case Q.Spawn{}:
      {==}
    case Q.Waiting{}:
      %Equal.sym(Bool, Laws.named_slot(name, Con{Q.Slot{slot_name, False{}, targeted}, rest}), True{}, wq.named_slot_match_true(name, slot_name, False{}, targeted, rest, h)) : {Bool.and(_, Bool.not(Laws.available_named(name, Con{Q.Slot{slot_name, False{}, targeted}, rest}))) == True{} : Bool}
      %Equal.sym(Bool, Laws.available_named(name, Con{Q.Slot{slot_name, False{}, targeted}, rest}), Laws.available_named(name, rest), wq.avail_busy_head(name, slot_name, targeted, rest)) : {Bool.and(True{}, Bool.not(_)) == True{} : Bool}
      no

# one named.go scan step on the top-level seen False path
def wq.named_wait_step(+name: Nat, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, name) : Bool},
  +ih_false: {Laws.named_wait_ok(name, Q.named.go(name, rest, False{}), rest) == True{} : Bool},
  +ih_true: {wq.waiting_no_available(name, Q.named.go(name, rest, True{}), rest) == True{} : Bool})
  -> {Laws.named_wait_ok(name, Q.named.at(same, available, slot_name, Q.named.go(name, rest, Bool.or(same, False{}))), Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      match available:
        case True{}:
          {==}
        case False{}:
          wq.named_wait_busy_lift(Q.named.go(name, rest, True{}), name, slot_name, targeted, rest, ev, ih_true)
    case False{}:
      +p = Q.named.go(name, rest, False{})
      %Equal.sym(Bool, Laws.named_wait_ok(name, p, Con{Q.Slot{slot_name, available, targeted}, rest}), Laws.named_wait_ok(name, p, rest), wq.named_wait_lift(p, name, Con{Q.Slot{slot_name, available, targeted}, rest}, rest, wq.named_slot_nomatch_tail(name, slot_name, available, targeted, rest, ev), wq.avail_nomatch_tail(name, slot_name, available, targeted, rest, ev))) : {_ == True{} : Bool}
      ih_false

# one named.go scan step when a matching busy slot was already seen
def wq.named_wait_seen_step(+name: Nat, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, name) : Bool},
  +ih: {wq.waiting_no_available(name, Q.named.go(name, rest, True{}), rest) == True{} : Bool})
  -> {wq.waiting_no_available(name, Q.named.at(same, available, slot_name, Q.named.go(name, rest, Bool.or(same, True{}))), Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      match available:
        case True{}:
          {==}
        case False{}:
          +p = Q.named.go(name, rest, True{})
          %Equal.sym(Bool, wq.waiting_no_available(name, p, Con{Q.Slot{slot_name, False{}, targeted}, rest}), wq.waiting_no_available(name, p, rest), wq.waiting_lift(p, name, Con{Q.Slot{slot_name, False{}, targeted}, rest}, rest, wq.avail_busy_head(name, slot_name, targeted, rest))) : {_ == True{} : Bool}
          ih
    case False{}:
      +p = Q.named.go(name, rest, True{})
      %Equal.sym(Bool, wq.waiting_no_available(name, p, Con{Q.Slot{slot_name, available, targeted}, rest}), wq.waiting_no_available(name, p, rest), wq.waiting_lift(p, name, Con{Q.Slot{slot_name, available, targeted}, rest}, rest, wq.avail_nomatch_tail(name, slot_name, available, targeted, rest, ev))) : {_ == True{} : Bool}
      ih

# after a matching busy slot, a scan does not wait on an available match
def wq.named_wait_seen(slots: List<&2, Q.Slot>, +name: Nat)
  -> {wq.waiting_no_available(name, Q.named.go(name, slots, True{}), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.named_wait_seen_step(name, Nat.is_eq(slot_name, name), available, slot_name, targeted, rest, {==}, wq.named_wait_seen(rest, name))

# named.go on the top-level seen False path: Waiting means a matching slot
# exists and none matching is available
def wq.named_wait_go(slots: List<&2, Q.Slot>, +name: Nat)
  -> {Laws.named_wait_ok(name, Q.named.go(name, slots, False{}), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.named_wait_step(name, Nat.is_eq(slot_name, name), available, slot_name, targeted, rest, {==}, wq.named_wait_go(rest, name), wq.named_wait_seen(rest, name))

def Laws.worker_queue_named_waiting_ok(slots, name):
  wq.named_wait_go(slots, name)

# Named: WQ6
# ----------

# named_spawn_ok is true for any plan that is not Spawn
def wq.spawn_ok_of_not_spawn(p: Q.Plan, +name: Nat, +slots: List<&2, Q.Slot>,
  +not_spawn: {Laws.is_spawn(p) == False{} : Bool})
  -> {Laws.named_spawn_ok(name, p, slots) == True{} : Bool}:
  match p:
    case Q.Assign{worker}:
      {==}
    case Q.Spawn{}:
      Logic.absurd_true({Laws.named_spawn_ok(name, Q.Spawn{}, slots) == True{} : Bool}, not_spawn)
    case Q.Waiting{}:
      {==}

# named_spawn_ok is unchanged when named_slot is
def wq.named_spawn_lift(p: Q.Plan, +name: Nat, full: List<&2, Q.Slot>, rest: List<&2, Q.Slot>,
  ns: {Laws.named_slot(name, full) == Laws.named_slot(name, rest) : Bool})
  -> {Laws.named_spawn_ok(name, p, full) == Laws.named_spawn_ok(name, p, rest) : Bool}:
  match p:
    case Q.Assign{worker}:
      {==}
    case Q.Spawn{}:
      Equal.cong(Bool, Bool, b => Bool.not(b), Laws.named_slot(name, full), Laws.named_slot(name, rest), ns)
    case Q.Waiting{}:
      {==}

# named.go after a matching busy slot never spawns
def wq.named_not_spawn_step(+name: Nat, same: Bool, +available: Bool, +slot_name: Nat, +rest: List<&2, Q.Slot>,
  +ih: {Laws.is_spawn(Q.named.go(name, rest, True{})) == False{} : Bool})
  -> {Laws.is_spawn(Q.named.at(same, available, slot_name, Q.named.go(name, rest, Bool.or(same, True{})))) == False{} : Bool}:
  match same:
    case True{}:
      match available:
        case True{}:
          {==}
        case False{}:
          ih
    case False{}:
      ih

def wq.named_seen_not_spawn(slots: List<&2, Q.Slot>, +name: Nat)
  -> {Laws.is_spawn(Q.named.go(name, slots, True{})) == False{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.named_not_spawn_step(name, Nat.is_eq(slot_name, name), available, slot_name, rest, wq.named_seen_not_spawn(rest, name))

# one named.go scan step on the top-level seen False path
def wq.named_spawn_step(+name: Nat, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, name) : Bool},
  +ih_false: {Laws.named_spawn_ok(name, Q.named.go(name, rest, False{}), rest) == True{} : Bool},
  +not_spawn_true: {Laws.is_spawn(Q.named.go(name, rest, True{})) == False{} : Bool})
  -> {Laws.named_spawn_ok(name, Q.named.at(same, available, slot_name, Q.named.go(name, rest, Bool.or(same, False{}))), Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      match available:
        case True{}:
          {==}
        case False{}:
          wq.spawn_ok_of_not_spawn(Q.named.go(name, rest, True{}), name, Con{Q.Slot{slot_name, False{}, targeted}, rest}, not_spawn_true)
    case False{}:
      +p = Q.named.go(name, rest, False{})
      %Equal.sym(Bool, Laws.named_spawn_ok(name, p, Con{Q.Slot{slot_name, available, targeted}, rest}), Laws.named_spawn_ok(name, p, rest), wq.named_spawn_lift(p, name, Con{Q.Slot{slot_name, available, targeted}, rest}, rest, wq.named_slot_nomatch_tail(name, slot_name, available, targeted, rest, ev))) : {_ == True{} : Bool}
      ih_false

# named.go on the top-level seen False path: Spawn means no matching slot
def wq.named_spawn_go(slots: List<&2, Q.Slot>, +name: Nat)
  -> {Laws.named_spawn_ok(name, Q.named.go(name, slots, False{}), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.named_spawn_step(name, Nat.is_eq(slot_name, name), available, slot_name, targeted, rest, {==}, wq.named_spawn_go(rest, name), wq.named_seen_not_spawn(rest, name))

def Laws.worker_queue_named_spawn_ok(slots, name):
  wq.named_spawn_go(slots, name)
