import Base
import ./verify.bend as V
import ./headless_task.bend as Ht

type Bar is Data:
  Exempt{}
  Waived{}
  Needs{pct: Nat}

type Mark is Data:
  Unmeasured{}
  Measured{caught: Nat, ran: Nat, planned: Nat, at: Nat}

type Gauge is Data:
  Gauge{bar: Bar, mark: Mark}

type Strength is Data:
  Strong{}
  Weak{}
  Unshown{}
  Free{}

type Label is Data:
  Verified{}
  Failed{}
  Unverified{}
  Passed{}
  Uncertified{}

type Step is Data:
  Measure{index: Nat}
  End{label: Label}

def enough(pct: Nat, caught: Nat, ran: Nat) -> Bool:
  Nat.is_le(Nat.mul(pct, ran), Nat.mul(100n, caught))

def strength.caught(enough: Bool) -> Strength:
  match enough:
    case True{}:
      Strong{}
    case False{}:
      Weak{}

def strength.ran(some: Bool, pct: Nat, caught: Nat, ran: Nat) -> Strength:
  match some:
    case True{}:
      strength.caught(enough(pct, caught, ran))
    case False{}:
      Weak{}

def strength.full(full: Bool, pct: Nat, caught: Nat, +ran: Nat) -> Strength:
  match full:
    case True{}:
      strength.ran(Bool.not(Nat.is_eq(ran, 0n)), pct, caught, ran)
    case False{}:
      Unshown{}

def strength.on(same: Bool, pct: Nat, caught: Nat, +ran: Nat, planned: Nat) -> Strength:
  match same:
    case True{}:
      strength.full(Nat.is_le(planned, ran), pct, caught, ran)
    case False{}:
      Unshown{}

def strength.mark(pct: Nat, now: Nat, m: Mark) -> Strength:
  match m:
    case Unmeasured{}:
      Unshown{}
    case Measured{caught, ran, planned, at}:
      strength.on(Nat.is_eq(at, now), pct, caught, ran, planned)

def strength.needs(pct: Nat, now: Nat, m: Mark) -> Strength:
  match pct:
    case 0n:
      Free{}
    case 1n+p:
      strength.mark(1n+p, now, m)

def strength(now: Nat, g: Gauge) -> Strength:
  match g:
    case Gauge{b, m}:
      match b:
        case Exempt{}:
          Free{}
        case Waived{}:
          Free{}
        case Needs{pct}:
          strength.needs(pct, now, m)

def is_strong(s: Strength) -> Bool:
  match s:
    case Strong{}:
      True{}
    case Weak{}:
      False{}
    case Unshown{}:
      False{}
    case Free{}:
      False{}

def blocks(s: Strength) -> Bool:
  match s:
    case Strong{}:
      False{}
    case Weak{}:
      True{}
    case Unshown{}:
      True{}
    case Free{}:
      False{}

def shown(+now: Nat, gs: List<&2, Gauge>) -> Bool:
  match gs:
    case Nil{}:
      False{}
    case Con{g, t}:
      Bool.or(is_strong(strength(now, g)), shown(now, t))

def clear(+now: Nat, gs: List<&2, Gauge>) -> Bool:
  match gs:
    case Nil{}:
      True{}
    case Con{g, t}:
      Bool.and(Bool.not(blocks(strength(now, g))), clear(now, t))

def certified(+now: Nat, +gs: List<&2, Gauge>) -> Bool:
  Bool.and(shown(now, gs), clear(now, gs))

def lift(l: V.Label) -> Label:
  match l:
    case V.Verified{}:
      Verified{}
    case V.Failed{}:
      Failed{}
    case V.Unverified{}:
      Unverified{}
    case V.Passed{}:
      Passed{}

def passes(l: V.Label) -> Bool:
  match l:
    case V.Verified{}:
      True{}
    case V.Failed{}:
      False{}
    case V.Unverified{}:
      False{}
    case V.Passed{}:
      True{}

def label.cert(ok: Bool, l: V.Label) -> Label:
  match ok:
    case True{}:
      lift(l)
    case False{}:
      Uncertified{}

def label.pass(p: Bool, ok: Bool, l: V.Label) -> Label:
  match p:
    case True{}:
      label.cert(ok, l)
    case False{}:
      lift(l)

def label(+l: V.Label, now: Nat, gs: List<&2, Gauge>) -> Label:
  label.pass(passes(l), certified(now, gs), l)

def unmeasured(now: Nat, g: Gauge) -> Bool:
  match g:
    case Gauge{b, m}:
      match b:
        case Exempt{}:
          False{}
        case Waived{}:
          False{}
        case Needs{pct}:
          match pct:
            case 0n:
              False{}
            case 1n+p:
              match m:
                case Unmeasured{}:
                  True{}
                case Measured{caught, ran, planned, at}:
                  Bool.not(Nat.is_eq(at, now))

def due.pick(open: Bool, i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match open:
    case True{}:
      Some{i}
    case False{}:
      rest

def due(+now: Nat, gs: List<&2, Gauge>, +i: Nat) -> Maybe<&2, Nat>:
  match gs:
    case Nil{}:
      None{}
    case Con{g, t}:
      due.pick(unmeasured(now, g), i, due(now, t, 1n+i))

def settle.due(d: Maybe<&2, Nat>, l: V.Label, now: Nat, gs: List<&2, Gauge>) -> Step:
  match d:
    case None{}:
      End{label(l, now, gs)}
    case Some{i}:
      Measure{i}

def settle.pass(p: Bool, l: V.Label, +now: Nat, +gs: List<&2, Gauge>) -> Step:
  match p:
    case True{}:
      settle.due(due(now, gs, 0n), l, now, gs)
    case False{}:
      End{lift(l)}

def settle(+l: V.Label, now: Nat, gs: List<&2, Gauge>) -> Step:
  settle.pass(passes(l), l, now, gs)

def put.mark(m: Mark, g: Gauge) -> Gauge:
  match g:
    case Gauge{b, old}:
      Gauge{b, m}

def put.cons(h: Gauge, r: Maybe<&2, List<&2, Gauge>>) -> Maybe<&2, List<&2, Gauge>>:
  match r:
    case None{}:
      None{}
    case Some{t}:
      Some{h <> t}

def put(i: Nat, m: Mark, gs: List<&2, Gauge>) -> Maybe<&2, List<&2, Gauge>>:
  match i:
    case 0n:
      match gs:
        case Nil{}:
          None{}
        case Con{h, t}:
          Some{put.mark(m, h) <> t}
    case 1n+p:
      match gs:
        case Nil{}:
          None{}
        case Con{h, t}:
          put.cons(h, put(p, m, t))

def record.put(r: Maybe<&2, List<&2, Gauge>>, old: List<&2, Gauge>) -> Bool & List<&2, Gauge>:
  match r:
    case None{}:
      (False{}, old)
    case Some{gs}:
      (True{}, gs)

def record(who: V.Actor, i: Nat, m: Mark, +gs: List<&2, Gauge>) -> Bool & List<&2, Gauge>:
  match who:
    case V.Owner{}:
      (False{}, gs)
    case V.Worker{}:
      (False{}, gs)
    case V.Verifier{}:
      record.put(put(i, m, gs), gs)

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

def exit.held(held: Bool, base: Nat, now: Nat, slots: List<&2, V.Slot>, gs: List<&2, Gauge>) -> Nat:
  match held:
    case True{}:
      exit.cert(Bool.or(Bool.not(V.some(slots)), certified(now, gs)), base)
    case False{}:
      V.exit.code(False{}, base)

def exit(base: Nat, +now: Nat, +slots: List<&2, V.Slot>, gs: List<&2, Gauge>) -> Nat:
  exit.held(V.holds(now, slots), base, now, slots, gs)
