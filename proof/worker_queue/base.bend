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

# Work conservation: occupancy and spawning
# -----------------------------------------
# PROOF: WC1 follows occupy.go by induction on the slot list (a slot named
# n becomes unavailable, others keep their availability). WC2 and WC3 use
# the plan characterisations (WQ2 for Any, the Named scan's Waiting meaning
# a matching slot and no available match, WQ7 for Fresh): occupying or
# spawning never adds an available slot and never drops a name, so a
# waiting plan stays waiting. WC4 is WC2/WC3 by the plan.

def wq.or_false_l(b: Bool) -> {Bool.or(False{}, b) == b : Bool}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def wq.or_false_r(a: Bool) -> {Bool.or(a, False{}) == a : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

def wq.or_true_r(a: Bool) -> {Bool.or(a, True{}) == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

def wq.and_left_false(+a: Bool, +b: Bool, +fa: {a == False{} : Bool}) -> {Bool.and(a, b) == False{} : Bool}:
  match a:
    case True{}:
      Logic.absurd_true({Bool.and(True{}, b) == False{} : Bool}, fa)
    case False{}:
      {==}

def wq.or_and_false(a: Bool, b: Bool) -> {Bool.or(Bool.and(a, False{}), b) == b : Bool}:
  %Equal.sym(Bool, Bool.and(a, False{}), False{}, wq.and_false_r(a)) : {Bool.or(_, b) == b : Bool}
  wq.or_false_l(b)

def wq.false_of_not(+b: Bool, +h: {Bool.not(b) == True{} : Bool}) -> {b == False{} : Bool}:
  match b:
    case True{}:
      Logic.absurd({True{} == False{} : Bool}, h)
    case False{}:
      {==}

def wq.or_false_l_fact(+a: Bool, -b: Bool, +h: {Bool.or(a, b) == False{} : Bool}) -> {a == False{} : Bool}:
  match a:
    case True{}:
      Logic.absurd_true({a == False{} : Bool}, h)
    case False{}:
      {==}

def wq.or_false_r_fact(+a: Bool, -b: Bool, +h: {Bool.or(a, b) == False{} : Bool}) -> {b == False{} : Bool}:
  match a:
    case True{}:
      Logic.absurd_true({b == False{} : Bool}, h)
    case False{}:
      h

def wq.imp_bool(+a: Bool, -b: Bool, f: {a == True{} : Bool} -> {b == True{} : Bool})
  -> {Bool.or(Bool.not(a), b) == True{} : Bool}:
  match a:
    case True{}:
      f({==})
    case False{}:
      {==}

def wq.imp_false_new(+a: Bool, -b: Bool, up: {a == True{} : Bool} -> {b == True{} : Bool},
  +fb: {b == False{} : Bool}) -> {a == False{} : Bool}:
  match a:
    case True{}:
      Logic.absurd_true({a == False{} : Bool}, Equal.trans(Bool, True{}, b, False{}, Equal.sym(Bool, b, True{}, up({==})), fb))
    case False{}:
      {==}

def wq.named_facts(slots: List<&2, Q.Slot>, +n: Nat, p: Q.Plan, +w: {Laws.is_waiting(p) == True{} : Bool},
  +nw: {Laws.named_wait_ok(n, p, slots) == True{} : Bool})
  -> {Bool.and(Laws.named_slot(n, slots), Bool.not(Laws.available_named(n, slots))) == True{} : Bool}:
  match p:
    case Q.Assign{worker}:
      Logic.absurd({Bool.and(Laws.named_slot(n, slots), Bool.not(Laws.available_named(n, slots))) == True{} : Bool}, w)
    case Q.Spawn{}:
      Logic.absurd({Bool.and(Laws.named_slot(n, slots), Bool.not(Laws.available_named(n, slots))) == True{} : Bool}, w)
    case Q.Waiting{}:
      nw

def wq.fresh_not_waiting(slots: List<&2, Q.Slot>) -> {Laws.is_waiting(Q.plan(Q.Fresh{}, slots)) == False{} : Bool}:
  {==}

# occupy keeps every name of the list
def wq.occupy_named_slot_at(same: Bool, +slot_name: Nat, +available: Bool, +targeted: Nat, +later: List<&2, Q.Slot>,
  +rest: List<&2, Q.Slot>, +x: Nat,
  +ih: {Laws.named_slot(x, later) == Laws.named_slot(x, rest) : Bool})
  -> {Laws.named_slot(x, Q.occupy.at(same, slot_name, available, targeted, later)) == Laws.named_slot(x, Con{Q.Slot{slot_name, available, targeted}, rest}) : Bool}:
  match same:
    case True{}:
      %Equal.sym(Bool, Laws.named_slot(x, later), Laws.named_slot(x, rest), ih) : {Bool.or(Nat.is_eq(slot_name, x), _) == Bool.or(Nat.is_eq(slot_name, x), Laws.named_slot(x, rest)) : Bool}
      {==}
    case False{}:
      %Equal.sym(Bool, Laws.named_slot(x, later), Laws.named_slot(x, rest), ih) : {Bool.or(Nat.is_eq(slot_name, x), _) == Bool.or(Nat.is_eq(slot_name, x), Laws.named_slot(x, rest)) : Bool}
      {==}

def wq.occupy_named_slot_go(+slots: List<&2, Q.Slot>, +n: Nat, +x: Nat)
  -> {Laws.named_slot(x, Q.occupy.go(n, slots)) == Laws.named_slot(x, slots) : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.occupy_named_slot_at(Nat.is_eq(slot_name, n), slot_name, available, targeted, Q.occupy.go(n, rest), rest, x, wq.occupy_named_slot_go(rest, n, x))

def wq.occupy_named_slot(+slots: List<&2, Q.Slot>, +n: Nat, +x: Nat)
  -> {Laws.named_slot(x, Q.occupy(n, slots)) == Laws.named_slot(x, slots) : Bool}:
  wq.occupy_named_slot_go(slots, n, x)

# an available name after occupying was available before
def wq.occupy_avail_at(same: Bool, +slot_name: Nat, +available: Bool, +targeted: Nat, +later: List<&2, Q.Slot>,
  +n: Nat, +rest: List<&2, Q.Slot>, +x: Nat,
  +h: {Laws.available_named(x, Q.occupy.at(same, slot_name, available, targeted, later)) == True{} : Bool},
  ih: {Laws.available_named(x, later) == True{} : Bool} -> {Laws.available_named(x, rest) == True{} : Bool})
  -> {Laws.available_named(x, Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      +h1 = Equal.trans(Bool, Laws.available_named(x, later),
        Bool.or(Bool.and(Nat.is_eq(slot_name, x), False{}), Laws.available_named(x, later)), True{},
        Equal.sym(Bool, Bool.or(Bool.and(Nat.is_eq(slot_name, x), False{}), Laws.available_named(x, later)), Laws.available_named(x, later),
          wq.or_and_false(Nat.is_eq(slot_name, x), Laws.available_named(x, later))), h)
      wq.or_r(Bool.and(Nat.is_eq(slot_name, x), available), Laws.available_named(x, rest), ih(h1))
    case False{}:
      wq.or_left_right(Bool.and(Nat.is_eq(slot_name, x), available), Laws.available_named(x, later),
        {Laws.available_named(x, Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool},
        fl => wq.or_l(Bool.and(Nat.is_eq(slot_name, x), available), Laws.available_named(x, rest), fl),
        fr => wq.or_r(Bool.and(Nat.is_eq(slot_name, x), available), Laws.available_named(x, rest), ih(fr)),
        h)

def wq.occupy_avail_go(+slots: List<&2, Q.Slot>, +n: Nat, +x: Nat,
  +h: {Laws.available_named(x, Q.occupy.go(n, slots)) == True{} : Bool})
  -> {Laws.available_named(x, slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.available_named(x, Nil{}) == True{} : Bool}, h)
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.occupy_avail_at(Nat.is_eq(slot_name, n), slot_name, available, targeted, Q.occupy.go(n, rest), n, rest, x, h,
            late => wq.occupy_avail_go(rest, n, x, late))

def wq.occupy_avail(+slots: List<&2, Q.Slot>, +n: Nat, +x: Nat,
  +h: {Laws.available_named(x, Q.occupy(n, slots)) == True{} : Bool})
  -> {Laws.available_named(x, slots) == True{} : Bool}:
  wq.occupy_avail_go(slots, n, x, h)

# WC1: occupying n leaves no available slot named n
def wq.occupy_unavailable_at(same: Bool, +n: Nat, +slot_name: Nat, +available: Bool, +targeted: Nat, +later: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, n) : Bool},
  +ih: {Laws.available_named(n, later) == False{} : Bool})
  -> {Laws.available_named(n, Q.occupy.at(same, slot_name, available, targeted, later)) == False{} : Bool}:
  match same:
    case True{}:
      %Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), False{}), False{}, wq.and_false_r(Nat.is_eq(slot_name, n))) : {Bool.or(_, Laws.available_named(n, later)) == False{} : Bool}
      %Equal.sym(Bool, Bool.or(False{}, Laws.available_named(n, later)), Laws.available_named(n, later), wq.or_false_l(Laws.available_named(n, later))) : {_ == False{} : Bool}
      ih
    case False{}:
      +iseq_false = Equal.sym(Bool, False{}, Nat.is_eq(slot_name, n), ev)
      +af = wq.and_left_false(Nat.is_eq(slot_name, n), available, iseq_false)
      +af_sym = Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), available), False{}, af)
      %af_sym : {Bool.or(_, Laws.available_named(n, later)) == False{} : Bool}
      %Equal.sym(Bool, Bool.or(False{}, Laws.available_named(n, later)), Laws.available_named(n, later), wq.or_false_l(Laws.available_named(n, later))) : {_ == False{} : Bool}
      ih

def wq.occupy_unavailable_go(+slots: List<&2, Q.Slot>, +n: Nat)
  -> {Laws.available_named(n, Q.occupy.go(n, slots)) == False{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.occupy_unavailable_at(Nat.is_eq(slot_name, n), n, slot_name, available, targeted, Q.occupy.go(n, rest), {==}, wq.occupy_unavailable_go(rest, n))

def wq.occupy_unavailable(+slots: List<&2, Q.Slot>, +n: Nat)
  -> {Laws.available_named(n, Q.occupy(n, slots)) == False{} : Bool}:
  wq.occupy_unavailable_go(slots, n)

def wq.occupy_unavailable_ok(+slots: List<&2, Q.Slot>, +name: Nat)
  -> {Laws.occupy_leaves_none(name, slots) == True{} : Bool}:
  wq.not_of_false(Laws.available_named(name, Q.occupy(name, slots)), wq.occupy_unavailable(slots, name))

def Laws.worker_queue_occupy_worker_unavailable(slots, name):
  wq.occupy_unavailable_ok(slots, name)

# occupy never creates availability: has_available after implies before
def wq.has_avail_occupy_at(same: Bool, +slot_name: Nat, +available: Bool, +targeted: Nat, +later: List<&2, Q.Slot>,
  +n: Nat, +rest: List<&2, Q.Slot>,
  +h: {Laws.has_available(Q.occupy.at(same, slot_name, available, targeted, later)) == True{} : Bool},
  ih: {Laws.has_available(later) == True{} : Bool} -> {Laws.has_available(rest) == True{} : Bool})
  -> {Laws.has_available(Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool}:
  match same:
    case True{}:
      +h1 = Equal.trans(Bool, Laws.has_available(later), Bool.or(False{}, Laws.has_available(later)), True{},
        Equal.sym(Bool, Bool.or(False{}, Laws.has_available(later)), Laws.has_available(later), wq.or_false_l(Laws.has_available(later))), h)
      wq.or_r(available, Laws.has_available(rest), ih(h1))
    case False{}:
      wq.or_left_right(available, Laws.has_available(later),
        {Laws.has_available(Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool},
        fa => wq.or_l(available, Laws.has_available(rest), fa),
        fr => wq.or_r(available, Laws.has_available(rest), ih(fr)),
        h)

def wq.has_avail_occupy_go(+slots: List<&2, Q.Slot>, +n: Nat,
  +h: {Laws.has_available(Q.occupy.go(n, slots)) == True{} : Bool})
  -> {Laws.has_available(slots) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.has_available(Nil{}) == True{} : Bool}, h)
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.has_avail_occupy_at(Nat.is_eq(slot_name, n), slot_name, available, targeted, Q.occupy.go(n, rest), n, rest, h,
            late => wq.has_avail_occupy_go(rest, n, late))

def wq.has_avail_occupy(+slots: List<&2, Q.Slot>, +n: Nat,
  +h: {Laws.has_available(Q.occupy(n, slots)) == True{} : Bool})
  -> {Laws.has_available(slots) == True{} : Bool}:
  wq.has_avail_occupy_go(slots, n, h)

# occupying keeps the list non-empty exactly
def wq.empty_occupy_at(same: Bool, +slot_name: Nat, +available: Bool, +targeted: Nat, +later: List<&2, Q.Slot>)
  -> {Laws.empty_slots(Q.occupy.at(same, slot_name, available, targeted, later)) == False{} : Bool}:
  match same:
    case True{}:
      {==}
    case False{}:
      {==}

def wq.empty_occupy_go(+slots: List<&2, Q.Slot>, +n: Nat)
  -> {Laws.empty_slots(Q.occupy.go(n, slots)) == Laws.empty_slots(slots) : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.empty_occupy_at(Nat.is_eq(slot_name, n), slot_name, available, targeted, Q.occupy.go(n, rest))

def wq.empty_occupy(+slots: List<&2, Q.Slot>, +n: Nat)
  -> {Laws.empty_slots(Q.occupy(n, slots)) == Laws.empty_slots(slots) : Bool}:
  wq.empty_occupy_go(slots, n)

# spawning adds a busy slot: availability and emptiness of the list
def wq.spawned_avail_part(+x: Nat, +slots: List<&2, Q.Slot>)
  -> {Laws.available_named(x, Q.spawned(slots)) == Laws.available_named(x, slots) : Bool}:
  wq.or_and_false(Nat.is_eq(0n, x), Laws.available_named(x, slots))

def wq.spawned_avail(+slots: List<&2, Q.Slot>, +x: Nat)
  -> {Laws.available_named(x, Q.spawned(slots)) == Laws.available_named(x, slots) : Bool}:
  wq.spawned_avail_part(x, slots)

def wq.spawned_has_avail(+slots: List<&2, Q.Slot>)
  -> {Laws.has_available(Q.spawned(slots)) == Laws.has_available(slots) : Bool}:
  wq.or_false_l(Laws.has_available(slots))

# Named: Waiting means a matching slot and no available match
def wq.seen_wait_step(+n: Nat, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, n) : Bool},
  +na: {Laws.available_named(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == False{} : Bool},
  ih: {Laws.available_named(n, rest) == False{} : Bool} -> {Laws.is_waiting(Q.named.go(n, rest, True{})) == True{} : Bool})
  -> {Laws.is_waiting(Q.named.at(same, available, slot_name, Q.named.go(n, rest, Bool.or(same, True{})))) == True{} : Bool}:
  match same:
    case True{}:
      +eq_true = Equal.sym(Bool, True{}, Nat.is_eq(slot_name, n), ev)
      +h2 = Equal.cong(Bool, Bool, x => Bool.and(x, available), Nat.is_eq(slot_name, n), True{}, eq_true)
      +na2 = Equal.trans(Bool, Bool.or(available, Laws.available_named(n, rest)),
        Bool.or(Bool.and(Nat.is_eq(slot_name, n), available), Laws.available_named(n, rest)), False{},
        Equal.cong(Bool, Bool, b => Bool.or(b, Laws.available_named(n, rest)), available,
          Bool.and(Nat.is_eq(slot_name, n), available), Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), available), available, h2)),
        na)
      +avail_false = wq.or_false_l_fact(available, Laws.available_named(n, rest), na2)
      +na_rest = wq.or_false_r_fact(available, Laws.available_named(n, rest), na2)
      %Equal.sym(Bool, available, False{}, avail_false) : {Laws.is_waiting(Q.named.at(True{}, _, slot_name, Q.named.go(n, rest, Bool.or(True{}, True{})))) == True{} : Bool}
      ih(na_rest)
    case False{}:
      +na_rest = wq.or_false_r_fact(Bool.and(Nat.is_eq(slot_name, n), available), Laws.available_named(n, rest), na)
      ih(na_rest)

def wq.seen_waiting(+slots: List<&2, Q.Slot>, +n: Nat,
  +na: {Laws.available_named(n, slots) == False{} : Bool})
  -> {Laws.is_waiting(Q.named.go(n, slots, True{})) == True{} : Bool}:
  match slots:
    case Nil{}:
      {==}
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.seen_wait_step(n, Nat.is_eq(slot_name, n), available, slot_name, targeted, rest, {==}, na,
            late => wq.seen_waiting(rest, n, late))

def wq.blocked_step(+n: Nat, same: Bool, +available: Bool, +slot_name: Nat, +targeted: Nat, +rest: List<&2, Q.Slot>,
  +ev: {same == Nat.is_eq(slot_name, n) : Bool},
  +ns: {Laws.named_slot(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == True{} : Bool},
  +na: {Laws.available_named(n, Con{Q.Slot{slot_name, available, targeted}, rest}) == False{} : Bool},
  tail: {Laws.named_slot(n, rest) == True{} : Bool} -> {Laws.available_named(n, rest) == False{} : Bool} -> {Laws.is_waiting(Q.named.go(n, rest, False{})) == True{} : Bool})
  -> {Laws.is_waiting(Q.named.at(same, available, slot_name, Q.named.go(n, rest, Bool.or(same, False{})))) == True{} : Bool}:
  match same:
    case True{}:
      +eq_true = Equal.sym(Bool, True{}, Nat.is_eq(slot_name, n), ev)
      +h2 = Equal.cong(Bool, Bool, x => Bool.and(x, available), Nat.is_eq(slot_name, n), True{}, eq_true)
      +na2 = Equal.trans(Bool, Bool.or(available, Laws.available_named(n, rest)),
        Bool.or(Bool.and(Nat.is_eq(slot_name, n), available), Laws.available_named(n, rest)), False{},
        Equal.cong(Bool, Bool, b => Bool.or(b, Laws.available_named(n, rest)), available,
          Bool.and(Nat.is_eq(slot_name, n), available), Equal.sym(Bool, Bool.and(Nat.is_eq(slot_name, n), available), available, h2)),
        na)
      +avail_false = wq.or_false_l_fact(available, Laws.available_named(n, rest), na2)
      +na_rest = wq.or_false_r_fact(available, Laws.available_named(n, rest), na2)
      %Equal.sym(Bool, available, False{}, avail_false) : {Laws.is_waiting(Q.named.at(True{}, _, slot_name, Q.named.go(n, rest, Bool.or(True{}, False{})))) == True{} : Bool}
      wq.seen_waiting(rest, n, na_rest)
    case False{}:
      +iseq_false = Equal.sym(Bool, False{}, Nat.is_eq(slot_name, n), ev)
      +ns_eq = wq.named_slot_nomatch_tail(n, slot_name, available, targeted, rest, ev)
      +ns_rest = Equal.trans(Bool, Laws.named_slot(n, rest), Laws.named_slot(n, Con{Q.Slot{slot_name, available, targeted}, rest}), True{},
        Equal.sym(Bool, Laws.named_slot(n, Con{Q.Slot{slot_name, available, targeted}, rest}), Laws.named_slot(n, rest), ns_eq), ns)
      +na_rest = wq.or_false_r_fact(Bool.and(Nat.is_eq(slot_name, n), available), Laws.available_named(n, rest), na)
      tail(ns_rest)(na_rest)

def wq.named_blocked_waits(+slots: List<&2, Q.Slot>, +n: Nat,
  +ns: {Laws.named_slot(n, slots) == True{} : Bool},
  +na: {Laws.available_named(n, slots) == False{} : Bool})
  -> {Laws.is_waiting(Q.plan(Q.Named{n}, slots)) == True{} : Bool}:
  match slots:
    case Nil{}:
      Logic.absurd({Laws.is_waiting(Q.plan(Q.Named{n}, Nil{})) == True{} : Bool}, ns)
    case Con{s, +rest}:
      match s:
        case Q.Slot{+slot_name, +available, +targeted}:
          wq.blocked_step(n, Nat.is_eq(slot_name, n), available, slot_name, targeted, rest, {==}, ns, na,
            ns2 => na2 => wq.named_blocked_waits(rest, n, ns2, na2))

# Any: Waiting implies no available slot and a non-empty list
def wq.any_waiting_facts(+slots: List<&2, Q.Slot>,
  +w: {Laws.is_waiting(Q.plan(Q.Any{}, slots)) == True{} : Bool})
  -> {Bool.and(Bool.not(Laws.has_available(slots)), Bool.not(Laws.empty_slots(slots))) == True{} : Bool}:
  Equal.trans(Bool, Laws.waits_when_all_busy(slots), Laws.is_waiting(Q.plan(Q.Any{}, slots)), True{},
    Equal.sym(Bool, Laws.is_waiting(Q.plan(Q.Any{}, slots)), Laws.waits_when_all_busy(slots), wq.any_not_waiting(slots)), w)

# WC2: Any waits at slots, then waits at occupy
def wq.any_waiting_imp_occupy(+slots: List<&2, Q.Slot>, +occ: Nat,
  +w: {Laws.is_waiting(Q.plan(Q.Any{}, slots)) == True{} : Bool})
  -> {Laws.is_waiting(Q.plan(Q.Any{}, Q.occupy(occ, slots))) == True{} : Bool}:
  +facts = wq.any_waiting_facts(slots, w)
  +hf = wq.false_of_not(Laws.has_available(slots),
    wq.and_l(Bool.not(Laws.has_available(slots)), Bool.not(Laws.empty_slots(slots)), facts))
  +ef = wq.false_of_not(Laws.empty_slots(slots),
    wq.and_r(Bool.not(Laws.has_available(slots)), Bool.not(Laws.empty_slots(slots)), facts))
  +new_hf = wq.imp_false_new(Laws.has_available(Q.occupy(occ, slots)), Laws.has_available(slots),
    h => wq.has_avail_occupy(slots, occ, h), hf)
  +new_noh = wq.not_of_false(Laws.has_available(Q.occupy(occ, slots)), new_hf)
  +new_e_f = Equal.trans(Bool, Laws.empty_slots(Q.occupy(occ, slots)), Laws.empty_slots(slots), False{}, wq.empty_occupy(slots, occ), ef)
  +new_noe = wq.not_of_false(Laws.empty_slots(Q.occupy(occ, slots)), new_e_f)
  +new_wait = wq.and_intro(Bool.not(Laws.has_available(Q.occupy(occ, slots))), Bool.not(Laws.empty_slots(Q.occupy(occ, slots))), new_noh, new_noe)
  Equal.trans(Bool, Laws.is_waiting(Q.plan(Q.Any{}, Q.occupy(occ, slots))), Laws.waits_when_all_busy(Q.occupy(occ, slots)), True{},
    wq.any_not_waiting(Q.occupy(occ, slots)), new_wait)

def wq.stays_occupy_any(+slots: List<&2, Q.Slot>, +occ: Nat)
  -> {Bool.or(Bool.not(Laws.is_waiting(Q.plan(Q.Any{}, slots))), Laws.is_waiting(Q.plan(Q.Any{}, Q.occupy(occ, slots)))) == True{} : Bool}:
  wq.imp_bool(Laws.is_waiting(Q.plan(Q.Any{}, slots)), Laws.is_waiting(Q.plan(Q.Any{}, Q.occupy(occ, slots))),
    w => wq.any_waiting_imp_occupy(slots, occ, w))

# WC2: a Named plan waiting at slots waits at occupy
def wq.named_waiting_facts(+slots: List<&2, Q.Slot>, +tname: Nat,
  +w: {Laws.is_waiting(Q.plan(Q.Named{tname}, slots)) == True{} : Bool})
  -> {Bool.and(Laws.named_slot(tname, slots), Bool.not(Laws.available_named(tname, slots))) == True{} : Bool}:
  wq.named_facts(slots, tname, Q.plan(Q.Named{tname}, slots), w, wq.named_wait_go(slots, tname))

def wq.named_waiting_imp_occupy(+slots: List<&2, Q.Slot>, +tname: Nat, +occ: Nat,
  +w: {Laws.is_waiting(Q.plan(Q.Named{tname}, slots)) == True{} : Bool})
  -> {Laws.is_waiting(Q.plan(Q.Named{tname}, Q.occupy(occ, slots))) == True{} : Bool}:
  +facts = wq.named_waiting_facts(slots, tname, w)
  +ns = wq.and_l(Laws.named_slot(tname, slots), Bool.not(Laws.available_named(tname, slots)), facts)
  +na = wq.and_r(Laws.named_slot(tname, slots), Bool.not(Laws.available_named(tname, slots)), facts)
  +naf = wq.false_of_not(Laws.available_named(tname, slots), na)
  +ns_new = Equal.trans(Bool, Laws.named_slot(tname, Q.occupy(occ, slots)), Laws.named_slot(tname, slots), True{},
    wq.occupy_named_slot(slots, occ, tname), ns)
  +new_af = wq.imp_false_new(Laws.available_named(tname, Q.occupy(occ, slots)), Laws.available_named(tname, slots),
    h => wq.occupy_avail(slots, occ, tname, h), naf)
  wq.named_blocked_waits(Q.occupy(occ, slots), tname, ns_new, new_af)

def wq.stays_occupy_named(+slots: List<&2, Q.Slot>, +tname: Nat, +occ: Nat)
  -> {Bool.or(Bool.not(Laws.is_waiting(Q.plan(Q.Named{tname}, slots))), Laws.is_waiting(Q.plan(Q.Named{tname}, Q.occupy(occ, slots)))) == True{} : Bool}:
  wq.imp_bool(Laws.is_waiting(Q.plan(Q.Named{tname}, slots)), Laws.is_waiting(Q.plan(Q.Named{tname}, Q.occupy(occ, slots))),
    w => wq.named_waiting_imp_occupy(slots, tname, occ, w))

def wq.stays_occupy(target: Q.Target, +slots: List<&2, Q.Slot>, +occ: Nat)
  -> {Laws.waiting_stays_occupy(occ, target, slots) == True{} : Bool}:
  match target:
    case Q.Any{}:
      wq.stays_occupy_any(slots, occ)
    case Q.Fresh{}:
      {==}
    case Q.Named{+name}:
      wq.stays_occupy_named(slots, name, occ)

def Laws.worker_queue_waiting_stays_under_occupy(slots, name, target):
  wq.stays_occupy(target, slots, name)

# WC3: spawn (a busy slot added in front) keeps a waiting plan waiting
def wq.any_waiting_imp_spawn(+slots: List<&2, Q.Slot>,
  +w: {Laws.is_waiting(Q.plan(Q.Any{}, slots)) == True{} : Bool})
  -> {Laws.is_waiting(Q.plan(Q.Any{}, Q.spawned(slots))) == True{} : Bool}:
  +facts = wq.any_waiting_facts(slots, w)
  +hf = wq.false_of_not(Laws.has_available(slots),
    wq.and_l(Bool.not(Laws.has_available(slots)), Bool.not(Laws.empty_slots(slots)), facts))
  +new_hf = Equal.trans(Bool, Laws.has_available(Q.spawned(slots)), Laws.has_available(slots), False{}, wq.spawned_has_avail(slots), hf)
  +new_noh = wq.not_of_false(Laws.has_available(Q.spawned(slots)), new_hf)
  +new_noe = wq.not_of_false(Laws.empty_slots(Q.spawned(slots)), {==})
  +new_wait = wq.and_intro(Bool.not(Laws.has_available(Q.spawned(slots))), Bool.not(Laws.empty_slots(Q.spawned(slots))), new_noh, new_noe)
  Equal.trans(Bool, Laws.is_waiting(Q.plan(Q.Any{}, Q.spawned(slots))), Laws.waits_when_all_busy(Q.spawned(slots)), True{},
    wq.any_not_waiting(Q.spawned(slots)), new_wait)

def wq.stays_spawn_any(+slots: List<&2, Q.Slot>)
  -> {Bool.or(Bool.not(Laws.is_waiting(Q.plan(Q.Any{}, slots))), Laws.is_waiting(Q.plan(Q.Any{}, Q.spawned(slots)))) == True{} : Bool}:
  wq.imp_bool(Laws.is_waiting(Q.plan(Q.Any{}, slots)), Laws.is_waiting(Q.plan(Q.Any{}, Q.spawned(slots))),
    w => wq.any_waiting_imp_spawn(slots, w))

def wq.named_waiting_imp_spawn(+slots: List<&2, Q.Slot>, +tname: Nat,
  +w: {Laws.is_waiting(Q.plan(Q.Named{tname}, slots)) == True{} : Bool})
  -> {Laws.is_waiting(Q.plan(Q.Named{tname}, Q.spawned(slots))) == True{} : Bool}:
  +facts = wq.named_waiting_facts(slots, tname, w)
  +ns = wq.and_l(Laws.named_slot(tname, slots), Bool.not(Laws.available_named(tname, slots)), facts)
  +na = wq.and_r(Laws.named_slot(tname, slots), Bool.not(Laws.available_named(tname, slots)), facts)
  +naf = wq.false_of_not(Laws.available_named(tname, slots), na)
  +ns_new = wq.or_r(Nat.is_eq(0n, tname), Laws.named_slot(tname, slots), ns)
  +new_af = Equal.trans(Bool, Laws.available_named(tname, Q.spawned(slots)), Laws.available_named(tname, slots), False{},
    wq.spawned_avail(slots, tname), naf)
  wq.named_blocked_waits(Q.spawned(slots), tname, ns_new, new_af)

def wq.stays_spawn_named(+slots: List<&2, Q.Slot>, +tname: Nat)
  -> {Bool.or(Bool.not(Laws.is_waiting(Q.plan(Q.Named{tname}, slots))), Laws.is_waiting(Q.plan(Q.Named{tname}, Q.spawned(slots)))) == True{} : Bool}:
  wq.imp_bool(Laws.is_waiting(Q.plan(Q.Named{tname}, slots)), Laws.is_waiting(Q.plan(Q.Named{tname}, Q.spawned(slots))),
    w => wq.named_waiting_imp_spawn(slots, tname, w))

def wq.stays_spawn(target: Q.Target, +slots: List<&2, Q.Slot>)
  -> {Laws.waiting_stays_spawn(target, slots) == True{} : Bool}:
  match target:
    case Q.Any{}:
      wq.stays_spawn_any(slots)
    case Q.Fresh{}:
      {==}
    case Q.Named{+name}:
      wq.stays_spawn_named(slots, name)

def Laws.worker_queue_waiting_stays_under_spawn(slots, target):
  wq.stays_spawn(target, slots)

# WC4: the effect of a started plan
def wq.or_not_self(+a: Bool) -> {Bool.or(Bool.not(a), a) == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

def wq.stays_same(target: Q.Target, +slots: List<&2, Q.Slot>)
  -> {Laws.waiting_stays_at(target, slots, slots) == True{} : Bool}:
  match target:
    case Q.Any{}:
      wq.or_not_self(Laws.is_waiting(Q.plan(Q.Any{}, slots)))
    case Q.Fresh{}:
      wq.or_not_self(Laws.is_waiting(Q.plan(Q.Fresh{}, slots)))
    case Q.Named{+name}:
      wq.or_not_self(Laws.is_waiting(Q.plan(Q.Named{name}, slots)))

def wq.stays_apply(plan: Q.Plan, target: Q.Target, +slots: List<&2, Q.Slot>)
  -> {Laws.waiting_stays_apply(plan, target, slots) == True{} : Bool}:
  match plan:
    case Q.Assign{name}:
      wq.stays_occupy(target, slots, name)
    case Q.Spawn{}:
      wq.stays_spawn(target, slots)
    case Q.Waiting{}:
      wq.stays_same(target, slots)

def Laws.worker_queue_apply_preserves_waiting(slots, target, plan):
  wq.stays_apply(plan, target, slots)
