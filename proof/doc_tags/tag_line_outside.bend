import Base
import ../base/logic/logic.bend as Logic
import ../../bend/doc_tags.bend as Dt
import ../../laws/doc_tags.bend as DocTags

def tlo.zero(-x: Nat, r: List<&2, Nat>, h: {Nat.is_lt(1n+List.length(&2, Nat, r), 1n) == True{} : Bool}) -> {List.get(&2, Nat, x <> r, 0n) == None{} : Maybe<&2, Nat>}:
  match r:
    case Nil{}:
      Logic.absurd({List.get(&2, Nat, [x], 0n) == None{} : Maybe<&2, Nat>}, h)
    case y <> u:
      Logic.absurd({List.get(&2, Nat, x <> y <> u, 0n) == None{} : Maybe<&2, Nat>}, h)

def tlo.none(t: List<&2, Nat>, m: Nat, h: {Nat.is_lt(List.length(&2, Nat, t), 1n+m) == True{} : Bool}) -> {List.get(&2, Nat, t, m) == None{} : Maybe<&2, Nat>}:
  match t m:
    case Nil{} m:
      {==}
    case x <> r 0n:
      tlo.zero(x, r, h)
    case x <> r 1n+p:
      tlo.none(r, p, h)

def tlo.at(+t: List<&2, Nat>, n: Nat, +x: Nat, h: {Nat.is_lt(List.length(&2, Nat, t), n) == True{} : Bool}) -> {(Dt.is_line(t, 0n, x), Dt.is_line(t, n, x)) == (False{}, False{}) : Bool & Bool}:
  match n:
    case 0n:
      {==}
    case 1n+m:
      %Equal.sym(Maybe<&2, Nat>, List.get(&2, Nat, t, m), None{}, tlo.none(t, m, h)) : {(False{}, Maybe.default(&2, Bool, Maybe.bind(&2, Nat, Bool, _, y => Some{Nat.is_eq(y, x)}), False{})) == (False{}, False{}) : Bool & Bool}
      {==}

def DocTags.tag_line_outside(t, n, x, h):
  tlo.at(t, n, x, h)
