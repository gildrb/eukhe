import Base
import ../../laws/delivery.bend as L
import ../../bend/delivery.bend as D

def balance(unused: Bool, first: D.Facts, again: D.Facts) ->
  L.delivery.retry(D.step(unused, first), again, unused) &
  {Nat.add(L.delivery.issued(D.step(unused, first)), L.delivery.budget(D.remaining(D.step(unused, first)))) == L.delivery.budget(unused) : Nat}:
  match unused first:
    case False{} _:
      ({==}, {==})
    case True{} D.Facts{False{}, _, _, _, _}:
      ({==}, {==})
    case True{} D.Facts{True{}, False{}, _, _, _}:
      ({==}, {==})
    case True{} D.Facts{True{}, True{}, False{}, _, _}:
      ({==}, {==})
    case True{} D.Facts{True{}, True{}, True{}, False{}, _}:
      ({==}, {==})
    case True{} D.Facts{True{}, True{}, True{}, True{}, False{}}:
      ({==}, {==})
    case True{} D.Facts{True{}, True{}, True{}, True{}, True{}}:
      ({==}, {==})

def extend(-A: Type, -B: Type, -issued: Nat, -left: Nat, -total: Nat, -start: Nat,
  here: A & {Nat.add(issued, left) == start : Nat}, later: B & {total == left : Nat}) ->
  A & {Nat.add(issued, total) == start : Nat}:
  (_, suffix) = later
  %Equal.sym(Nat, total, left, suffix) : A & {Nat.add(issued, _) == start : Nat}
  here

def history(rest: List<&2, D.Facts>, +unused: Bool, +first: D.Facts, again: D.Facts) ->
  L.delivery.retry(D.step(unused, first), again, unused) &
  {L.delivery.account(first <> rest, unused) == L.delivery.budget(unused) : Nat}:
  match rest:
    case Nil{}:
      balance(unused, first, again)
    case next <> tail:
      +result = D.step(unused, first)
      +left = D.remaining(result)
      extend(L.delivery.retry(result, again, unused), L.delivery.retry(D.step(left, next), first, left),
        L.delivery.issued(result), L.delivery.budget(left), L.delivery.account(next <> tail, left),
        L.delivery.budget(unused), balance(unused, first, again), history(tail, left, next, first))

def L.delivery_single_use(first, unused, again, rest):
  history(rest, unused, first, again)
