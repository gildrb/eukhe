import Base
import ../../bend/verify.bend as V

def passes(v: V.Verdict) -> Bool:
  match v:
    case V.Confirmed{}:
      True{}
    case V.Refuted{}:
      False{}
    case V.Broken{}:
      False{}
    case V.Unjudged{}:
      False{}

def fails(v: V.Verdict) -> Bool:
  match v:
    case V.Confirmed{}:
      False{}
    case V.Refuted{}:
      True{}
    case V.Broken{}:
      False{}
    case V.Unjudged{}:
      False{}

def took(now: Nat, s: V.Slot) -> Bool:
  match s:
    case V.Open{}:
      False{}
    case V.Judged{v, at}:
      Nat.is_eq(at, now)

def confirms(now: Nat, s: V.Slot) -> Bool:
  match s:
    case V.Open{}:
      False{}
    case V.Judged{v, at}:
      Bool.and(passes(v), Nat.is_eq(at, now))

def refutes(now: Nat, s: V.Slot) -> Bool:
  match s:
    case V.Open{}:
      False{}
    case V.Judged{v, at}:
      Bool.and(fails(v), Nat.is_eq(at, now))

def bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def confirmed(+now: Nat, slots: List<&2, V.Slot>) -> Nat:
  match slots:
    case Nil{}:
      0n
    case Con{s, t}:
      Nat.add(bit(confirms(now, s)), confirmed(now, t))

def refuted(+now: Nat, slots: List<&2, V.Slot>) -> Nat:
  match slots:
    case Nil{}:
      0n
    case Con{s, t}:
      Nat.add(bit(refutes(now, s)), refuted(now, t))

def label.ok(conf: Bool) -> V.Label:
  match conf:
    case True{}:
      V.Verified{}
    case False{}:
      V.Passed{}

def label.all(conf: Bool, all: Bool) -> V.Label:
  match all:
    case True{}:
      label.ok(conf)
    case False{}:
      V.Unverified{}

def label.of(conf: Bool, bad: Nat, good: Nat, n: Nat) -> V.Label:
  match bad:
    case 0n:
      match n:
        case 0n:
          V.Unverified{}
        case 1n+m:
          label.all(conf, Nat.is_eq(good, 1n+m))
    case 1n+p:
      V.Failed{}

def label(conf: Bool, +now: Nat, +slots: List<&2, V.Slot>) -> V.Label:
  label.of(conf, refuted(now, slots), confirmed(now, slots), List.length(&2, V.Slot, slots))

def all_confirmed(+now: Nat, +slots: List<&2, V.Slot>) -> Bool:
  Nat.is_eq(confirmed(now, slots), List.length(&2, V.Slot, slots))

def exit.of(all: Bool, base: Nat) -> Nat:
  match all:
    case True{}:
      base
    case False{}:
      Nat.max(base, 1n)

def exit(base: Nat, now: Nat, slots: List<&2, V.Slot>) -> Nat:
  exit.of(all_confirmed(now, slots), base)

def lead.step(j: Bool, rest: Nat) -> Nat:
  match j:
    case True{}:
      1n+rest
    case False{}:
      0n

def lead(+now: Nat, slots: List<&2, V.Slot>) -> Nat:
  match slots:
    case Nil{}:
      0n
    case Con{s, t}:
      lead.step(took(now, s), lead(now, t))

def reruns(+now: Nat, +s: V.Slot) -> Bool:
  Bool.and(took(now, s), Bool.not(Bool.or(confirms(now, s), refutes(now, s))))

def rerun.pick(open: Bool, s: V.Slot) -> V.Slot:
  match open:
    case True{}:
      V.Open{}
    case False{}:
      s

def rerun(+now: Nat, m: Maybe<&2, V.Slot>) -> Maybe<&2, V.Slot>:
  match m:
    case None{}:
      None{}
    case Some{+s}:
      Some{rerun.pick(reruns(now, s), s)}

def undo_open.of(before: Maybe<&2, V.Slot>) -> Maybe<&2, V.Slot>:
  match before:
    case None{}:
      Some{V.Open{}}
    case Some{s}:
      Some{s}

def undo_open(after: Maybe<&2, V.Slot>, before: Maybe<&2, V.Slot>) -> Maybe<&2, V.Slot>:
  match after:
    case None{}:
      None{}
    case Some{s}:
      match s:
        case V.Open{}:
          undo_open.of(before)
        case V.Judged{v, at}:
          Some{V.Judged{v, at}}

def opens(slots: List<&2, V.Slot>) -> Nat:
  match slots:
    case Nil{}:
      0n
    case Con{s, t}:
      match s:
        case V.Open{}:
          1n+opens(t)
        case V.Judged{v, at}:
          opens(t)

def nth(i: Nat, slots: List<&2, V.Slot>) -> Maybe<&2, V.Slot>:
  match i:
    case 0n:
      match slots:
        case Nil{}:
          None{}
        case Con{s, t}:
          Some{s}
    case 1n+p:
      match slots:
        case Nil{}:
          None{}
        case Con{s, t}:
          nth(p, t)

def pick(here: Bool, x: V.Slot, was: Maybe<&2, V.Slot>) -> Maybe<&2, V.Slot>:
  match here:
    case True{}:
      Some{x}
    case False{}:
      was

def slots(a: V.Acc) -> List<&2, V.Slot>:
  match a:
    case V.Acc{rev, slots, claimed, tries}:
      slots

def rev(a: V.Acc) -> Nat:
  match a:
    case V.Acc{rev, slots, claimed, tries}:
      rev

def claimed(a: V.Acc) -> Bool:
  match a:
    case V.Acc{rev, slots, claimed, tries}:
      claimed

def tries(a: V.Acc) -> Nat:
  match a:
    case V.Acc{rev, slots, claimed, tries}:
      tries

def admitted(r: Bool & V.Acc) -> Bool:
  (ok, a) = r
  ok

def after(r: Bool & V.Acc) -> V.Acc:
  (ok, a) = r
  a

def action(r: V.Action & V.Acc) -> V.Action:
  (x, a) = r
  x

def stepped(r: V.Action & V.Acc) -> V.Acc:
  (x, a) = r
  a

def is_owner(who: V.Actor) -> Bool:
  match who:
    case V.Owner{}:
      True{}
    case V.Worker{}:
      False{}
    case V.Verifier{}:
      False{}

def is_verifier(who: V.Actor) -> Bool:
  match who:
    case V.Owner{}:
      False{}
    case V.Worker{}:
      False{}
    case V.Verifier{}:
      True{}
