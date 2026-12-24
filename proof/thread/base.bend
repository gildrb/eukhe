import Base
import ../base/logic/logic.bend as Logic
import ../../bend/thread.bend as Th
import ../../spec/memory/thread.bend as S

def thb.and_l(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      Logic.absurd({False{} == True{} : Bool}, h)

def thb.and_r(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      Logic.absurd({b == True{} : Bool}, h)

def thb.and_i(a: Bool, -b: Bool, ea: {a == True{} : Bool}, eb: {b == True{} : Bool}) -> {Bool.and(a, b) == True{} : Bool}:
  match a:
    case True{}:
      eb
    case False{}:
      Logic.absurd({Bool.and(False{}, b) == True{} : Bool}, ea)

def thb.eq_refl(n: Nat) -> {Nat.is_eq(n, n) == True{} : Bool}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      thb.eq_refl(p)

def thb.log_keep(b: Bool, m: Th.Msg, rest: List<&2, Th.Msg>) -> {Th.log.keep(b, m, rest) == List.append(&2, Th.Msg, S.only(b, m), rest) : List<&2, Th.Msg>}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def thb.log_chat(+s: Nat, evs: List<&2, Th.Msg>) -> {Th.log(s, evs) == S.chat(s, evs) : List<&2, Th.Msg>}:
  match evs:
    case Nil{}:
      {==}
    case m <> +t:
      match m:
        case Th.Msg{+who, +body}:
          %thb.log_chat(s, t) : {Th.log.keep(Nat.is_eq(who, s), Th.Msg{who, body}, Th.log(s, t)) == List.append(&2, Th.Msg, S.only(Nat.is_eq(who, s), Th.Msg{who, body}), _) : List<&2, Th.Msg>}
          thb.log_keep(Nat.is_eq(who, s), Th.Msg{who, body}, Th.log(s, t))
