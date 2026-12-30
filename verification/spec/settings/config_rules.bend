import Base
import ../../bend/config.bend as Cf

def cr_first(here: Bool, v: Nat, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match here:
    case True{}:
      Some{v}
    case False{}:
      later

def cr_lookup(d: List<&2, Cf.Entry>, +j: Nat) -> Maybe<&2, Nat>:
  match d:
    case Nil{}:
      None{}
    case e <> t:
      match e:
        case Cf.Entry{k, v}:
          cr_first(Nat.is_eq(k, j), v, cr_lookup(t, j))

def cr_kept(w: Cf.Write, +j: Nat) -> Maybe<&2, Nat>:
  match w:
    case Cf.Refused{}:
      None{}
    case Cf.Wrote{d}:
      cr_lookup(d, j)

def cr_edit_key(e: Cf.Edit) -> Nat:
  match e:
    case Cf.Set{k, v}:
      k
    case Cf.Del{k}:
      k

def cr_in(+l: Cf.Leaf, ls: List<&2, Cf.Leaf>) -> Type:
  match ls:
    case Nil{}:
      Empty
    case +x <> t:
      Or({l == x : Cf.Leaf}, cr_in(l, t))

def cr_slot.pick(here: Bool, v: Cf.Val, later: Maybe<&2, Cf.Val>) -> Maybe<&2, Cf.Val>:
  match here:
    case True{}:
      Some{v}
    case False{}:
      later

def cr_slot(es: List<&2, Cf.Slot>, +p: Nat) -> Maybe<&2, Cf.Val>:
  match es:
    case Nil{}:
      None{}
    case x <> t:
      match x:
        case Cf.Slot{q, v}:
          cr_slot.pick(Nat.is_eq(q, p), v, cr_slot(t, p))

def cr_pref(c: Cf.Class) -> Bool:
  match c:
    case Cf.Pref{}:
      True{}
    case Cf.Limit{}:
      False{}
    case Cf.Prompt{}:
      False{}
    case Cf.Credential{}:
      False{}
    case Cf.Code{}:
      False{}

def cr_admits(t: Cf.Trust, c: Cf.Class) -> Bool:
  match t:
    case Cf.Trusted{}:
      True{}
    case Cf.Untrusted{}:
      cr_pref(c)

def cr_put(ok: Bool, k: Nat, v: Nat, rest: List<&2, Cf.Entry>) -> List<&2, Cf.Entry>:
  match ok:
    case True{}:
      Cf.Entry{k, v} <> rest
    case False{}:
      rest

def cr_effective(+t: Cf.Trust, g: List<&2, Cf.Entry>, items: List<&2, Cf.Item>) -> List<&2, Cf.Entry>:
  match items:
    case Nil{}:
      g
    case i <> rest:
      match i:
        case Cf.Item{k, c, v}:
          cr_put(cr_admits(t, c), k, v, cr_effective(t, g, rest))

def cr_only_guarded(items: List<&2, Cf.Item>, +k: Nat) -> Bool:
  match items:
    case Nil{}:
      True{}
    case i <> rest:
      match i:
        case Cf.Item{j, c, v}:
          Bool.and(Bool.not(Bool.and(cr_pref(c), Nat.is_eq(j, k))), cr_only_guarded(rest, k))
