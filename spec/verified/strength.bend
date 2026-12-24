import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/headless_task.bend as Ht
import ./verify.bend as S

def grade(whole: Bool, none: Bool, enough: Bool) -> St.Strength:
  match whole:
    case False{}:
      St.Unshown{}
    case True{}:
      match none:
        case True{}:
          St.Weak{}
        case False{}:
          match enough:
            case True{}:
              St.Strong{}
            case False{}:
              St.Weak{}

def strength(+now: Nat, g: St.Gauge) -> St.Strength:
  match g:
    case St.Gauge{b, m}:
      match b:
        case St.Exempt{}:
          St.Free{}
        case St.Waived{}:
          St.Free{}
        case St.Needs{pct}:
          match pct:
            case 0n:
              St.Free{}
            case 1n+q:
              match m:
                case St.Unmeasured{}:
                  St.Unshown{}
                case St.Measured{c, +r, p, at}:
                  grade(Bool.and(Nat.is_eq(at, now), Nat.is_le(p, r)), Nat.is_eq(r, 0n), Nat.is_le(Nat.mul(1n+q, r), Nat.mul(100n, c)))

def bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def strong(s: St.Strength) -> Bool:
  match s:
    case St.Strong{}:
      True{}
    case St.Weak{}:
      False{}
    case St.Unshown{}:
      False{}
    case St.Free{}:
      False{}

def blocking(s: St.Strength) -> Bool:
  match s:
    case St.Strong{}:
      False{}
    case St.Weak{}:
      True{}
    case St.Unshown{}:
      True{}
    case St.Free{}:
      False{}

def strongs(+now: Nat, gs: List<&2, St.Gauge>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{g, t}:
      Nat.add(bit(strong(strength(now, g))), strongs(now, t))

def blockers(+now: Nat, gs: List<&2, St.Gauge>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{g, t}:
      Nat.add(bit(blocking(strength(now, g))), blockers(now, t))

def certified(+now: Nat, +gs: List<&2, St.Gauge>) -> Bool:
  Bool.and(Bool.not(Nat.is_eq(strongs(now, gs), 0n)), Nat.is_eq(blockers(now, gs), 0n))

def label.ok(ok: Bool, good: St.Label) -> St.Label:
  match ok:
    case True{}:
      good
    case False{}:
      St.Uncertified{}

def label(l: V.Label, +now: Nat, +gs: List<&2, St.Gauge>) -> St.Label:
  match l:
    case V.Verified{}:
      label.ok(certified(now, gs), St.Verified{})
    case V.Failed{}:
      St.Failed{}
    case V.Unverified{}:
      St.Unverified{}
    case V.Passed{}:
      label.ok(certified(now, gs), St.Passed{})

def due_here(+now: Nat, g: St.Gauge) -> Bool:
  match g:
    case St.Gauge{b, m}:
      match b:
        case St.Exempt{}:
          False{}
        case St.Waived{}:
          False{}
        case St.Needs{pct}:
          match pct:
            case 0n:
              False{}
            case 1n+q:
              match m:
                case St.Unmeasured{}:
                  True{}
                case St.Measured{c, r, p, at}:
                  Bool.not(Nat.is_eq(at, now))

def lead.step(here: Bool, rest: Nat) -> Nat:
  match here:
    case True{}:
      0n
    case False{}:
      1n+rest

def lead(+now: Nat, gs: List<&2, St.Gauge>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{g, t}:
      lead.step(due_here(now, g), lead(now, t))

def dues(+now: Nat, gs: List<&2, St.Gauge>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{g, t}:
      Nat.add(bit(due_here(now, g)), dues(now, t))

def passing(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      True{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      True{}

def settle.of(due: Bool, l: V.Label, +now: Nat, +gs: List<&2, St.Gauge>) -> St.Step:
  match due:
    case True{}:
      St.Measure{lead(now, gs)}
    case False{}:
      St.End{label(l, now, gs)}

def settle.pass(p: Bool, +l: V.Label, +now: Nat, +gs: List<&2, St.Gauge>) -> St.Step:
  match p:
    case True{}:
      settle.of(Bool.not(Nat.is_eq(dues(now, gs), 0n)), l, now, gs)
    case False{}:
      St.End{label(l, now, gs)}

def settle(+l: V.Label, now: Nat, gs: List<&2, St.Gauge>) -> St.Step:
  settle.pass(passing(l), l, now, gs)

def bar(g: St.Gauge) -> St.Bar:
  match g:
    case St.Gauge{b, m}:
      b

def mark(g: St.Gauge) -> St.Mark:
  match g:
    case St.Gauge{b, m}:
      m

def nth(i: Nat, gs: List<&2, St.Gauge>) -> Maybe<&2, St.Gauge>:
  match i:
    case 0n:
      match gs:
        case Nil{}:
          None{}
        case Con{g, t}:
          Some{g}
    case 1n+p:
      match gs:
        case Nil{}:
          None{}
        case Con{g, t}:
          nth(p, t)

def is_verifier(who: V.Actor) -> Bool:
  match who:
    case V.Owner{}:
      False{}
    case V.Worker{}:
      False{}
    case V.Verifier{}:
      True{}

def admitted(r: Bool & List<&2, St.Gauge>) -> Bool:
  (ok, gs) = r
  ok

def after(r: Bool & List<&2, St.Gauge>) -> List<&2, St.Gauge>:
  (ok, gs) = r
  gs

def exit.cert(ok: Bool, base: Nat) -> Nat:
  match ok:
    case True{}:
      base
    case False{}:
      match base:
        case 0n:
          Ht.unjudged_code()
        case 1n+p:
          1n+p

def exit.all(all: Bool, base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>) -> Nat:
  match all:
    case True{}:
      exit.cert(Bool.or(Nat.is_eq(List.length(&2, V.Slot, slots), 0n), certified(now, gs)), base)
    case False{}:
      Nat.max(base, 1n)

def exit(base: Nat, +now: Nat, +slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>) -> Nat:
  exit.all(S.all_confirmed(now, slots), base, now, slots, gs)

def remark(m: St.Mark, x: Maybe<&2, St.Gauge>) -> Maybe<&2, St.Gauge>:
  match x:
    case None{}:
      None{}
    case Some{g}:
      match g:
        case St.Gauge{b, old}:
          Some{St.Gauge{b, m}}

def remark_if(here: Bool, m: St.Mark, x: Maybe<&2, St.Gauge>) -> Maybe<&2, St.Gauge>:
  match here:
    case True{}:
      remark(m, x)
    case False{}:
      x

def is_uncertified(l: St.Label) -> Bool:
  match l:
    case St.Verified{}:
      False{}
    case St.Failed{}:
      False{}
    case St.Unverified{}:
      False{}
    case St.Passed{}:
      False{}
    case St.Uncertified{}:
      True{}

def is_done(l: St.Label) -> Bool:
  match l:
    case St.Verified{}:
      True{}
    case St.Failed{}:
      False{}
    case St.Unverified{}:
      False{}
    case St.Passed{}:
      True{}
    case St.Uncertified{}:
      False{}

def ends_done(x: St.Step) -> Bool:
  match x:
    case St.Measure{i}:
      False{}
    case St.End{l}:
      is_done(l)
