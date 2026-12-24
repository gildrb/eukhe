import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ./verify.bend as SV
import ./strength.bend as S

def survives(o: At.Outcome) -> Bool:
  match o:
    case At.Survived{}:
      True{}
    case At.Clean{}:
      False{}
    case At.Unrun{}:
      False{}

def clean(o: At.Outcome) -> Bool:
  match o:
    case At.Survived{}:
      False{}
    case At.Clean{}:
      True{}
    case At.Unrun{}:
      False{}

def survivors(os: List<&2, At.Outcome>) -> Nat:
  match os:
    case Nil{}:
      0n
    case Con{o, t}:
      Nat.add(S.bit(survives(o)), survivors(t))

def cleans(os: List<&2, At.Outcome>) -> Nat:
  match os:
    case Nil{}:
      0n
    case Con{o, t}:
      Nat.add(S.bit(clean(o)), cleans(t))

def certified(+now: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, At.Outcome>) -> Bool:
  Bool.and(Nat.is_eq(survivors(os), 0n), Bool.and(Nat.is_eq(S.blockers(now, gs), 0n), Bool.or(Bool.not(Nat.is_eq(S.strongs(now, gs), 0n)), Nat.is_le(2n, cleans(os)))))

def label(l: V.Label, +now: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, At.Outcome>) -> St.Label:
  match l:
    case V.Verified{}:
      S.label.ok(certified(now, gs, os), St.Verified{})
    case V.Failed{}:
      St.Failed{}
    case V.Unverified{}:
      St.Unverified{}
    case V.Passed{}:
      S.label.ok(certified(now, gs, os), St.Passed{})

def exit.all(all: Bool, base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>) -> Nat:
  match all:
    case True{}:
      S.exit.cert(Bool.or(Nat.is_eq(List.length(&2, V.Slot, slots), 0n), certified(now, gs, os)), base)
    case False{}:
      Nat.max(base, 1n)

def exit(base: Nat, +now: Nat, +slots: List<&2, V.Slot>, gs: List<&2, St.Gauge>, os: List<&2, At.Outcome>) -> Nat:
  exit.all(SV.all_confirmed(now, slots), base, now, slots, gs, os)
