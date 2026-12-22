# eukhe: the proofs of area worker_queue
#
# PROOF: WQ1, WQ2, WQ3 and WQ8 follow the scan invariant of any.go
# (wq.pick_ok) by induction on the slot list: None means no slot is
# available; Picked names an available slot with its targeted count and no
# available slot has a lower count. keep_pick_ok compares the head count
# with the tail pick (head on ties) and preserves minimality. An empty list
# is Spawn. WQ7 is plan's Fresh arm. The Named laws follow named.go by
# induction on the slot list and on its seen flag, relating each head's
# match and availability to named_slot and available_named.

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

# Bool and Nat aids
# -----------------

# Bool.and == True splits
def wq.and_l(+a: Bool, -b: Bool, e: {Bool.and(a, b) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case False{}:
      e
    case True{}:
      {==}

def wq.and_r(+a: Bool, -b: Bool, e: {Bool.and(a, b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case False{}:
      Logic.absurd({b == True{} : Bool}, e)
    case True{}:
      e

# a true left or right side makes the or true
def wq.or_l(a: Bool, -b: Bool, h: {a == True{} : Bool}) -> {Bool.or(a, b) == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      Logic.absurd({Bool.or(False{}, b) == True{} : Bool}, h)

def wq.or_r(a: Bool, +b: Bool, h: {b == True{} : Bool}) -> {Bool.or(a, b) == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      h

# both sides true make and true
def wq.and_intro(-a: Bool, -b: Bool, ea: {a == True{} : Bool}, eb: {b == True{} : Bool})
  -> {Bool.and(a, b) == True{} : Bool}:
  %Equal.sym(Bool, a, True{}, ea) : {Bool.and(_, b) == True{} : Bool}
  eb

# false makes not true
def wq.not_of_false(b: Bool, e: {b == False{} : Bool}) -> {Bool.not(b) == True{} : Bool}:
  match b:
    case True{}:
      Logic.absurd_true({Bool.not(True{}) == True{} : Bool}, e)
    case False{}:
      {==}

# no number is below itself
def wq.lt_irrefl(k: Nat) -> {Nat.is_lt(k, k) == False{} : Bool}:
  match k:
    case 0n:
      {==}
    case 1n+p:
      wq.lt_irrefl(p)

# equal numbers are Nat-equal
def wq.eq_of_is_eq(a: Nat, b: Nat, h: {Nat.is_eq(a, b) == True{} : Bool}) -> {a == b : Nat}:
  match a b:
    case 0n 0n:
      {==}
    case 0n 1n+q:
      Logic.absurd({0n == 1n+q : Nat}, h)
    case 1n+p 0n:
      Logic.absurd({1n+p == 0n : Nat}, h)
    case 1n+p 1n+q:
      Equal.cong(Nat, Nat, n => 1n+n, p, q, wq.eq_of_is_eq(p, q, h))

# Any selection aids
# ------------------

# an or that is true comes from a true left side or a true right side
def wq.or_left_right(+x: Bool, -y: Bool, G: Type,
  fx: {x == True{} : Bool} -> G,
  fy: {y == True{} : Bool} -> G,
  h: {Bool.or(x, y) == True{} : Bool}) -> G:
  match x:
    case True{}:
      fx({==})
    case False{}:
      fy(h)

# lift a true or through implications on both sides
def wq.or_lift(+a: Bool, x: Bool, -y: Bool, +z: Bool,
  fx: {x == True{} : Bool} -> {a == True{} : Bool},
  fy: {y == True{} : Bool} -> {z == True{} : Bool},
  h: {Bool.or(x, y) == True{} : Bool}) -> {Bool.or(a, z) == True{} : Bool}:
  match x:
    case True{}:
      wq.or_l(a, z, fx({==}))
    case False{}:
      wq.or_r(a, z, fy(h))

# no number is below itself
def wq.not_lt_self(+n: Nat) -> {Bool.not(Nat.is_lt(n, n)) == True{} : Bool}:
  wq.not_of_false(Nat.is_lt(n, n), wq.lt_irrefl(n))

# a < b and b <= c give a < c
def wq.lt_le_trans(a: Nat, b: Nat, c: Nat,
  +ab: {Nat.is_lt(a, b) == True{} : Bool},
  +bc: {Nat.is_le(b, c) == True{} : Bool}) -> {Nat.is_lt(a, c) == True{} : Bool}:
  match a b c:
    case 0n 0n c:
      Logic.absurd({Nat.is_lt(0n, c) == True{} : Bool}, ab)
    case 0n 1n+q 0n:
      Logic.absurd({Nat.is_lt(0n, 0n) == True{} : Bool}, bc)
    case 0n 1n+q 1n+r:
      {==}
    case 1n+p 0n c:
      Logic.absurd({Nat.is_lt(1n+p, c) == True{} : Bool}, ab)
    case 1n+p 1n+q 0n:
      Logic.absurd({Nat.is_lt(1n+p, 0n) == True{} : Bool}, bc)
    case 1n+p 1n+q 1n+r:
      wq.lt_le_trans(p, q, r, ab, bc)

# b <= c and not a < c give not a < b
def wq.not_lt_mono(+a: Nat, +b: Nat, +c: Nat,
  +bc: {Nat.is_le(b, c) == True{} : Bool},
  +h: {Bool.not(Nat.is_lt(a, c)) == True{} : Bool}) -> {Bool.not(Nat.is_lt(a, b)) == True{} : Bool}:
  match a b c:
    case 0n 0n c:
      {==}
    case 0n 1n+q 0n:
      Logic.absurd({Bool.not(Nat.is_lt(0n, 1n+q)) == True{} : Bool}, bc)
    case 0n 1n+q 1n+r:
      h
    case 1n+p 0n c:
      {==}
    case 1n+p 1n+q 0n:
      Logic.absurd({Bool.not(Nat.is_lt(1n+p, 1n+q)) == True{} : Bool}, bc)
    case 1n+p 1n+q 1n+r:
      wq.not_lt_mono(p, q, r, bc, h)

# a <= b is false means a is not below b
def wq.not_lt_of_not_le(a: Nat, b: Nat,
  +h: {Nat.is_le(a, b) == False{} : Bool}) -> {Bool.not(Nat.is_lt(a, b)) == True{} : Bool}:
  match a b:
    case 0n 0n:
      Logic.absurd_true({Bool.not(Nat.is_lt(0n, 0n)) == True{} : Bool}, h)
    case 0n 1n+q:
      Logic.absurd_true({Bool.not(Nat.is_lt(0n, 1n+q)) == True{} : Bool}, h)
    case 1n+p 0n:
      {==}
    case 1n+p 1n+q:
      wq.not_lt_of_not_le(p, q, h)

# rewrite a no_available_less claim across equal limits
def wq.no_less_rewrite(slots: List<&2, Q.Slot>, +limit1: Nat, +limit2: Nat,
  +eq: {limit2 == limit1 : Nat},
  +h: {Laws.no_available_less(limit2, slots) == True{} : Bool})
  -> {Laws.no_available_less(limit1, slots) == True{} : Bool}:
  %eq : {Laws.no_available_less(_, slots) == True{} : Bool}
  h

# if no slot is available then no available slot is below any limit
def wq.no_less_of_no_available(slots: List<&2, Q.Slot>, +limit: Nat,
  +h: {Bool.not(Laws.has_available(slots)) == True{} : Bool})
  -> {Laws.no_available_less(limit, slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          match available:
            case False{}:
              wq.no_less_of_no_available(rest, limit, h)
            case True{}:
              Logic.absurd({Laws.no_available_less(limit, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}, h)

# no available slot below limit2 and limit <= limit2: none below limit
def wq.no_less_mono(slots: List<&2, Q.Slot>, +limit: Nat, +limit2: Nat,
  +le: {Nat.is_le(limit, limit2) == True{} : Bool},
  +h: {Laws.no_available_less(limit2, slots) == True{} : Bool})
  -> {Laws.no_available_less(limit, slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{slot_name, available, +targeted}:
          match available:
            case False{}:
              wq.no_less_mono(rest, limit, limit2, le, h)
            case True{}:
              +hl = wq.and_l(Bool.not(Nat.is_lt(targeted, limit2)), Laws.no_available_less(limit2, rest), h)
              +hr = wq.and_r(Bool.not(Nat.is_lt(targeted, limit2)), Laws.no_available_less(limit2, rest), h)
              +nl = wq.not_lt_mono(targeted, limit, limit2, le, hl)
              +nr = wq.no_less_mono(rest, limit, limit2, le, hr)
              wq.and_intro(Bool.not(Nat.is_lt(targeted, limit)), Laws.no_available_less(limit, rest), nl, nr)

# an available head with matching name and count witnesses the target
def wq.has_targeted_head(+n: Nat, +count: Nat, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +hs: {Nat.is_eq(slot_name, n) == True{} : Bool},
  +ht: {Nat.is_eq(targeted, count) == True{} : Bool})
  -> {Laws.has_available_named_targeted(n, count, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}:
  +both = wq.and_intro(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count), hs, ht)
  wq.or_l(Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count)),
    Laws.has_available_named_targeted(n, count, rest), both)

# a matching available tail keeps the targeted witness under an available head
def wq.has_targeted_rest(+n: Nat, +count: Nat, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +hr: {Laws.has_available_named_targeted(n, count, rest) == True{} : Bool})
  -> {Laws.has_available_named_targeted(n, count, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}:
  wq.or_r(Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count)),
    Laws.has_available_named_targeted(n, count, rest), hr)

# a targeted available slot is an available slot of that name
def wq.avail_of_targeted(slots: List<&2, Q.Slot>, +n: Nat, +count: Nat,
  +h: {Laws.has_available_named_targeted(n, count, slots) == True{} : Bool})
  -> {Laws.available_named(n, slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.available_named(n, Nil{}) == True{} : Bool}, h)
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, available, +targeted}:
          match available:
            case False{}:
              +ih = wq.avail_of_targeted(rest, n, count, h)
              %Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), False{}), False{}, wq.and_false_r(Nat.is_eq(slot_name, n))) : {Bool.or(_, Laws.available_named(n, rest)) == True{} : Bool}
              ih
            case True{}:
              +res = wq.or_lift(Nat.is_eq(slot_name, n),
                Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count)),
                Laws.has_available_named_targeted(n, count, rest),
                Laws.available_named(n, rest),
                hs => wq.and_l(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, count), hs),
                hr => wq.avail_of_targeted(rest, n, count, hr),
                h)
              %Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), True{}), Nat.is_eq(slot_name, n), wq.and_true_r(Nat.is_eq(slot_name, n))) : {Bool.or(_, Laws.available_named(n, rest)) == True{} : Bool}
              res

# a targeted available slot makes the queue have an available slot
def wq.has_available_of_targeted(slots: List<&2, Q.Slot>, +n: Nat, +count: Nat,
  +h: {Laws.has_available_named_targeted(n, count, slots) == True{} : Bool})
  -> {Laws.has_available(slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.has_available(Nil{}) == True{} : Bool}, h)
    case Con{s, rest}:
      match s:
        case Q.Slot{slot_name, available, targeted}:
          match available:
            case False{}:
              wq.has_available_of_targeted(rest, n, count, h)
            case True{}:
              {==}

# the witness a minimal-targeted claim needs, given the head match is true
def wq.min_head_case(+full: List<&2, Q.Slot>, +rest: List<&2, Q.Slot>, +n: Nat, +t: Nat, +slot_name: Nat, +targeted: Nat,
  +he: {Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, t)) == True{} : Bool},
  +ml: {Laws.no_available_less(t, full) == True{} : Bool})
  -> {Laws.min_named_available.from(n, full, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}:
  +hs = wq.and_l(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, t), he)
  +ht = wq.and_r(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, t), he)
  +eq = Equal.sym(Nat, targeted, t, wq.eq_of_is_eq(targeted, t, ht))
  +nl = wq.no_less_rewrite(full, targeted, t, eq, ml)
  +head = wq.and_intro(Nat.is_eq(slot_name, n), Laws.no_available_less(targeted, full), hs, nl)
  wq.or_l(Bool.and(Nat.is_eq(slot_name, n), Laws.no_available_less(targeted, full)),
    Laws.min_named_available.from(n, full, rest), head)

# the witness a minimal-targeted claim needs, given the tail already has it
def wq.min_rest_case(+full: List<&2, Q.Slot>, +rest: List<&2, Q.Slot>, +n: Nat, +t: Nat, +slot_name: Nat, +targeted: Nat,
  +min_rest: {Laws.min_named_available.from(n, full, rest) == True{} : Bool})
  -> {Laws.min_named_available.from(n, full, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool}:
  wq.or_r(Bool.and(Nat.is_eq(slot_name, n), Laws.no_available_less(targeted, full)),
    Laws.min_named_available.from(n, full, rest), min_rest)

# a targeted available slot with no available lower count witnesses
# min_named_available
def wq.min_of_parts(slots: List<&2, Q.Slot>, +full: List<&2, Q.Slot>, +n: Nat, +t: Nat,
  +occ: {Laws.has_available_named_targeted(n, t, slots) == True{} : Bool},
  +ml: {Laws.no_available_less(t, full) == True{} : Bool})
  -> {Laws.min_named_available.from(n, full, slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.min_named_available.from(n, full, Nil{}) == True{} : Bool}, occ)
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, available, +targeted}:
          match available:
            case False{}:
              wq.min_of_parts(rest, full, n, t, occ, ml)
            case True{}:
              wq.or_left_right(
                Bool.and(Nat.is_eq(slot_name, n), Nat.is_eq(targeted, t)),
                Laws.has_available_named_targeted(n, t, rest),
                {Laws.min_named_available.from(n, full, Con{Q.Slot{slot_name, True{}, targeted}, rest}) == True{} : Bool},
                he => wq.min_head_case(full, rest, n, t, slot_name, targeted, he, ml),
                hr => wq.min_rest_case(full, rest, n, t, slot_name, targeted,
                  wq.min_of_parts(rest, full, n, t, hr, ml)),
                occ)

# The scan invariant: a pick names an available slot with that count, no
# available slot has a lower count, and None means no slot is available
def wq.pick_ok(+slots: List<&2, Q.Slot>, pick: Q.Pick) -> Bool:
  match pick:
    case Q.NoPick{}:
      Bool.not(Laws.has_available(slots))
    case Q.Picked{+name, +targeted}:
      Bool.and(Laws.has_available_named_targeted(name, targeted, slots),
        Laws.no_available_less(targeted, slots))

# a busy head leaves the scan invariant unchanged
def wq.pick_ok_busy_head(rest: List<&2, Q.Slot>, +slot_name: Nat, +targeted: Nat, pick: Q.Pick,
  +ih: {wq.pick_ok(rest, pick) == True{} : Bool})
  -> {wq.pick_ok(Con{Q.Slot{slot_name, False{}, targeted}, rest}, pick) == True{} : Bool}:
  match pick:
    case Q.NoPick{}:
      ih
    case Q.Picked{name, targeted_pick}:
      ih

# keeping the head candidate against a tail pick preserves and improves the
# invariant
def wq.keep_pick_ok(+rest: List<&2, Q.Slot>, +name: Nat, +targeted: Nat, +rest_name: Nat, +rest_targeted: Nat,
  le: Bool, +ev: {Nat.is_le(targeted, rest_targeted) == le : Bool},
  +ht_rest: {Laws.has_available_named_targeted(rest_name, rest_targeted, rest) == True{} : Bool},
  +nl_rest: {Laws.no_available_less(rest_targeted, rest) == True{} : Bool})
  -> {wq.pick_ok(Con{Q.Slot{name, True{}, targeted}, rest}, Q.any.pick(name, targeted, rest_name, rest_targeted, le)) == True{} : Bool}:
  match le:
    case True{}:
      +ht = wq.has_targeted_head(name, targeted, name, targeted, rest, wq.eq_refl(name), wq.eq_refl(targeted))
      +nlr = wq.no_less_mono(rest, targeted, rest_targeted, ev, nl_rest)
      +nlf = wq.and_intro(Bool.not(Nat.is_lt(targeted, targeted)), Laws.no_available_less(targeted, rest), wq.not_lt_self(targeted), nlr)
      wq.and_intro(Laws.has_available_named_targeted(name, targeted, Con{Q.Slot{name, True{}, targeted}, rest}),
        Laws.no_available_less(targeted, Con{Q.Slot{name, True{}, targeted}, rest}), ht, nlf)
    case False{}:
      +ht = wq.has_targeted_rest(rest_name, rest_targeted, name, targeted, rest, ht_rest)
      +nlt = wq.not_lt_of_not_le(targeted, rest_targeted, ev)
      +nlf = wq.and_intro(Bool.not(Nat.is_lt(targeted, rest_targeted)), Laws.no_available_less(rest_targeted, rest), nlt, nl_rest)
      wq.and_intro(Laws.has_available_named_targeted(rest_name, rest_targeted, Con{Q.Slot{name, True{}, targeted}, rest}),
        Laws.no_available_less(rest_targeted, Con{Q.Slot{name, True{}, targeted}, rest}), ht, nlf)

# an available head keeps the scan invariant
def wq.any_go_head_pick_ok(+rest: List<&2, Q.Slot>, +name: Nat, +targeted: Nat, pick: Q.Pick,
  +ih: {wq.pick_ok(rest, pick) == True{} : Bool})
  -> {wq.pick_ok(Con{Q.Slot{name, True{}, targeted}, rest}, Q.any.keep(name, targeted, pick)) == True{} : Bool}:
  match pick:
    case Q.NoPick{}:
      +ht = wq.has_targeted_head(name, targeted, name, targeted, rest, wq.eq_refl(name), wq.eq_refl(targeted))
      +nl_rest = wq.no_less_of_no_available(rest, targeted, ih)
      +nl_full = wq.and_intro(Bool.not(Nat.is_lt(targeted, targeted)), Laws.no_available_less(targeted, rest), wq.not_lt_self(targeted), nl_rest)
      wq.and_intro(Laws.has_available_named_targeted(name, targeted, Con{Q.Slot{name, True{}, targeted}, rest}),
        Laws.no_available_less(targeted, Con{Q.Slot{name, True{}, targeted}, rest}), ht, nl_full)
    case Q.Picked{+rest_name, +rest_targeted}:
      +ht_rest = wq.and_l(Laws.has_available_named_targeted(rest_name, rest_targeted, rest), Laws.no_available_less(rest_targeted, rest), ih)
      +nl_rest = wq.and_r(Laws.has_available_named_targeted(rest_name, rest_targeted, rest), Laws.no_available_less(rest_targeted, rest), ih)
      wq.keep_pick_ok(rest, name, targeted, rest_name, rest_targeted, Nat.is_le(targeted, rest_targeted), {==}, ht_rest, nl_rest)

# any.go returns a pick satisfying the scan invariant
def wq.any_go_pick_ok(slots: List<&2, Q.Slot>)
  -> {wq.pick_ok(slots, Q.any.go(slots)) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+name, available, +targeted}:
          match available:
            case False{}:
              wq.pick_ok_busy_head(rest, name, targeted, Q.any.go(rest), wq.any_go_pick_ok(rest))
            case True{}:
              wq.any_go_head_pick_ok(rest, name, targeted, Q.any.go(rest), wq.any_go_pick_ok(rest))

# an Any pick that Assigns names an available slot
def wq.pick_assign_ok(+slots: List<&2, Q.Slot>, pick: Q.Pick,
  +ok: {wq.pick_ok(slots, pick) == True{} : Bool})
  -> {Laws.assign_names_available(Q.any.plan(pick), slots) == True{} : Bool}:
  match pick:
    case Q.NoPick{}:
      {==}
    case Q.Picked{+name, +targeted}:
      +ht = wq.and_l(Laws.has_available_named_targeted(name, targeted, slots), Laws.no_available_less(targeted, slots), ok)
      wq.avail_of_targeted(slots, name, targeted, ht)

# WQ1: Any assigns an available slot
def wq.any_assign(slots: List<&2, Q.Slot>)
  -> {Laws.assign_names_available(Q.any(slots), slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{+s, +rest}:
      wq.pick_assign_ok(Con{s, rest}, Q.any.go(Con{s, rest}), wq.any_go_pick_ok(Con{s, rest}))

def Laws.worker_queue_any_assign_available(slots):
  wq.any_assign(slots)

# an Any plan on a non-empty list waits exactly when no slot is available
def wq.pick_not_waiting(+s: Q.Slot, +rest: List<&2, Q.Slot>, pick: Q.Pick,
  +ok: {wq.pick_ok(Con{s, rest}, pick) == True{} : Bool})
  -> {Laws.is_waiting(Q.any.plan(pick)) == Laws.waits_when_all_busy(Con{s, rest}) : Bool}:
  match pick:
    case Q.NoPick{}:
      %Equal.sym(Bool, Bool.not(Laws.has_available(Con{s, rest})), True{}, ok) : {True{} == Bool.and(_, Bool.not(Laws.empty_slots(Con{s, rest}))) : Bool}
      {==}
    case Q.Picked{+name, +targeted}:
      +ht = wq.and_l(Laws.has_available_named_targeted(name, targeted, Con{s, rest}), Laws.no_available_less(targeted, Con{s, rest}), ok)
      +hv = wq.has_available_of_targeted(Con{s, rest}, name, targeted, ht)
      %Equal.sym(Bool, Laws.has_available(Con{s, rest}), True{}, hv) : {False{} == Bool.and(Bool.not(_), Bool.not(Laws.empty_slots(Con{s, rest}))) : Bool}
      {==}

# Any waits exactly when the list is non-empty and all slots are busy
def wq.any_not_waiting(slots: List<&2, Q.Slot>)
  -> {Laws.is_waiting(Q.any(slots)) == Laws.waits_when_all_busy(slots) : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{+s, +rest}:
      wq.pick_not_waiting(s, rest, Q.any.go(Con{s, rest}), wq.any_go_pick_ok(Con{s, rest}))

def Laws.worker_queue_any_never_waits_when_free(slots):
  wq.any_not_waiting(slots)

# an Any pick plan is never Spawn
def wq.any_plan_not_spawn(pick: Q.Pick) -> {Laws.is_spawn(Q.any.plan(pick)) == False{} : Bool}:
  match pick:
    case Q.NoPick{}:
      {==}
    case Q.Picked{name, targeted}:
      {==}

# Any spawns exactly on an empty slot list
def Laws.worker_queue_any_spawns_iff_empty(slots):
  match slots:
    case Nil{}:
      {==}
    case Con{s, rest}:
      wq.any_plan_not_spawn(Q.any.go(Con{s, rest}))

# WQ8: an Any Assign names a minimal-targeted available slot
def wq.pick_least_ok(+slots: List<&2, Q.Slot>, pick: Q.Pick,
  +ok: {wq.pick_ok(slots, pick) == True{} : Bool})
  -> {Laws.any_least_targeted_ok(Q.any.plan(pick), slots) == True{} : Bool}:
  match pick:
    case Q.NoPick{}:
      {==}
    case Q.Picked{+name, +targeted}:
      +ht = wq.and_l(Laws.has_available_named_targeted(name, targeted, slots), Laws.no_available_less(targeted, slots), ok)
      +nl = wq.and_r(Laws.has_available_named_targeted(name, targeted, slots), Laws.no_available_less(targeted, slots), ok)
      wq.min_of_parts(slots, slots, name, targeted, ht, nl)

def Laws.worker_queue_any_least_targeted(slots):
  match slots:
    case Nil{}:
      {==}
    case Con{+s, +rest}:
      wq.pick_least_ok(Con{s, rest}, Q.any.go(Con{s, rest}), wq.any_go_pick_ok(Con{s, rest}))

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
