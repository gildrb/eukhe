import Base
import ../../bend/aux_fallback.bend as Af
import ../../laws/aux_fallback/model.bend as AuxFallback
import ../base/bool.bend as LBool
import ../base/logic/bool.bend as LLogicBool
import ../base/logic/logic.bend as LLogicLogic
import ../base/logic/nat.bend as LLogicNat

def ppr.key_eq_true(a: Af.Key, b: Af.Key, +h: {Af.Key.eq(a, b) == True{} : Bool}) -> {a == b : Af.Key}:
  match a b:
    case Af.K{+ap, +as1, +ar} Af.K{+bp, +bs1, +br}:
      +i = Bool.and(Nat.is_eq(as1, bs1), Nat.is_eq(ar, br))
      +ep = LLogicNat.eq_of_is_eq(ap, bp, LLogicBool.and_l(Nat.is_eq(ap, bp), i, h))
      +hs = LLogicBool.and_r(Nat.is_eq(ap, bp), i, h)
      +es = LLogicNat.eq_of_is_eq(as1, bs1, LLogicBool.and_l(Nat.is_eq(as1, bs1), Nat.is_eq(ar, br), hs))
      +er = LLogicNat.eq_of_is_eq(ar, br, LLogicBool.and_r(Nat.is_eq(as1, bs1), Nat.is_eq(ar, br), hs))
      %ep : {Af.K{ap, as1, ar} == Af.K{_, bs1, br} : Af.Key}
      %es : {Af.K{ap, as1, ar} == Af.K{ap, _, br} : Af.Key}
      %er : {Af.K{ap, as1, ar} == Af.K{ap, as1, _} : Af.Key}
      {==}

def ppr.rep_seen(c: Bool, +sh: List<&2, Af.Key>, +kk: Af.Key, +k: Af.Key, +t: List<&2, Af.Ev>, +ec: {Af.Key.eq(kk, k) == c : Bool}, es: {Af.listed(sh, kk) == True{} : Bool}, ih: {Af.listed(Af.subs(t), k) == True{} : Bool} -> {Bool.or(Af.listed(sh, k), Af.listed(Af.notes(t), k)) == True{} : Bool}, h: {Bool.or(c, Af.listed(Af.subs(t), k)) == True{} : Bool}) -> {Bool.or(Af.listed(sh, k), Af.listed(Af.notes(t), k)) == True{} : Bool}:
  match c:
    case True{}:
      %ppr.key_eq_true(kk, k, ec) : {Bool.or(Af.listed(sh, _), Af.listed(Af.notes(t), _)) == True{} : Bool}
      %Equal.sym(Bool, Af.listed(sh, kk), True{}, es) : {Bool.or(_, Af.listed(Af.notes(t), kk)) == True{} : Bool}
      {==}
    case False{}:
      ih(h)

def ppr.rep_new(c: Bool, +sh: List<&2, Af.Key>, +k: Af.Key, +t: List<&2, Af.Ev>, ih: {Af.listed(Af.subs(t), k) == True{} : Bool} -> {Bool.or(Bool.or(c, Af.listed(sh, k)), Af.listed(Af.notes(t), k)) == True{} : Bool}, h: {Bool.or(c, Af.listed(Af.subs(t), k)) == True{} : Bool}) -> {Bool.or(Af.listed(sh, k), Bool.or(c, Af.listed(Af.notes(t), k))) == True{} : Bool}:
  match c:
    case True{}:
      LBool.ppr.or_r(Af.listed(sh, k), Bool.or(True{}, Af.listed(Af.notes(t), k)), {==})
    case False{}:
      ih(h)

def ppr.rep_fb(seen: Bool, +sh: List<&2, Af.Key>, +kk: Af.Key, +k: Af.Key, +t: List<&2, Af.Ev>, +es: {Af.listed(sh, kk) == seen : Bool}, ih: {Af.listed(Af.subs(t), k) == True{} : Bool} -> {Bool.or(Af.listed(Af.shown(seen, kk, sh), k), Af.listed(Af.notes(t), k)) == True{} : Bool}, h: {Bool.or(Af.Key.eq(kk, k), Af.listed(Af.subs(Af.noted(seen, kk, t)), k)) == True{} : Bool}) -> {Bool.or(Af.listed(sh, k), Af.listed(Af.notes(Af.noted(seen, kk, t)), k)) == True{} : Bool}:
  match seen:
    case True{}:
      ppr.rep_seen(Af.Key.eq(kk, k), sh, kk, k, t, {==}, es, ih, h)
    case False{}:
      ppr.rep_new(Af.Key.eq(kk, k), sh, k, t, ih, h)

def ppr.rep_put(r: Af.Route, +sh: List<&2, Af.Key>, +k: Af.Key, +t: List<&2, Af.Ev>, ih: {Af.listed(Af.subs(t), k) == True{} : Bool} -> {Bool.or(Af.listed(Af.after(r, sh), k), Af.listed(Af.notes(t), k)) == True{} : Bool}, h: {Af.listed(Af.subs(Af.put(r, sh, t)), k) == True{} : Bool}) -> {Bool.or(Af.listed(sh, k), Af.listed(Af.notes(Af.put(r, sh, t)), k)) == True{} : Bool}:
  match r:
    case Af.Session{}:
      ih(h)
    case Af.Routed{}:
      ih(h)
    case Af.Fallback{+kk}:
      ppr.rep_fb(Af.listed(sh, kk), sh, kk, k, t, {==}, ih, h)

def ppr.rep_go(ps: List<&2, Af.Pass>, +sh: List<&2, Af.Key>, +k: Af.Key) -> {Af.listed(Af.subs(Af.go(ps, sh)), k) == True{} : Bool} -> {Bool.or(Af.listed(sh, k), Af.listed(Af.notes(Af.go(ps, sh)), k)) == True{} : Bool}:
  match ps:
    case Nil{}:
      h => LLogicLogic.absurd({Bool.or(Af.listed(sh, k), False{}) == True{} : Bool}, h)
    case +x <> +rest:
      +sh2 = Af.after(Af.decide(x), sh)
      ih = ppr.rep_go(rest, sh2, k)
      h => ppr.rep_put(Af.decide(x), sh, k, Af.go(rest, sh2), ih, h)

def ppr.fallback_is_reported(ps: List<&2, Af.Pass>, +k: Af.Key, h: {Af.listed(Af.subs(Af.run(ps)), k) == True{} : Bool}) -> {Af.listed(Af.notes(Af.run(ps)), k) == True{} : Bool}:
  ppr.rep_go(ps, Nil{}, k)(h)

def AuxFallback.fallback_is_reported(ps, k, h):
  ppr.fallback_is_reported(ps, k, h)
