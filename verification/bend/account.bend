import Base

type Mark is Data:
  Free{}
  Until{t: Nat}
  Dead{}

type In is Data:
  In{now: Nat, cap: Nat, waits: Nat, marks: List<&2, Mark>}

type Choice is Data:
  Use{a: Nat}
  Hold{a: Nat, until: Nat}
  Quota{a: Nat, until: Nat}
  Login{}

type Soon is Data:
  Soon{a: Nat, t: Nat}

def free(+now: Nat, m: Mark) -> Bool:
  match m:
    case Free{}:
      True{}
    case Until{t}:
      Nat.is_le(t, now)
    case Dead{}:
      False{}

def first.of(hit: Bool, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{0n}
    case False{}:
      match rest:
        case None{}:
          None{}
        case Some{a}:
          Some{1n+a}

def first(+now: Nat, ms: List<&2, Mark>) -> Maybe<&2, Nat>:
  match ms:
    case Nil{}:
      None{}
    case m <> t:
      first.of(free(now, m), first(now, t))

def later(r: Maybe<&2, Soon>) -> Maybe<&2, Soon>:
  match r:
    case None{}:
      None{}
    case Some{s}:
      match s:
        case Soon{a, t}:
          Some{Soon{1n+a, t}}

def soonest.pick(first: Bool, +u: Nat, +a: Nat, +t: Nat) -> Maybe<&2, Soon>:
  match first:
    case True{}:
      Some{Soon{0n, u}}
    case False{}:
      Some{Soon{1n+a, t}}

def soonest.until(+u: Nat, r: Maybe<&2, Soon>) -> Maybe<&2, Soon>:
  match r:
    case None{}:
      Some{Soon{0n, u}}
    case Some{s}:
      match s:
        case Soon{+a, +t}:
          soonest.pick(Nat.is_le(u, t), u, a, t)

def soonest.of(m: Mark, r: Maybe<&2, Soon>) -> Maybe<&2, Soon>:
  match m:
    case Free{}:
      later(r)
    case Until{u}:
      soonest.until(u, r)
    case Dead{}:
      later(r)

def soonest(ms: List<&2, Mark>) -> Maybe<&2, Soon>:
  match ms:
    case Nil{}:
      None{}
    case m <> t:
      soonest.of(m, soonest(t))

def waits_for(+now: Nat, +cap: Nat, waits: Nat, t: Nat) -> Bool:
  match waits:
    case 0n:
      False{}
    case 1n+w:
      Nat.is_le(t, Nat.add(now, cap))

def limited.of(go: Bool, +a: Nat, +t: Nat) -> Choice:
  match go:
    case True{}:
      Hold{a, t}
    case False{}:
      Quota{a, t}

def limited(+now: Nat, +cap: Nat, waits: Nat, r: Maybe<&2, Soon>) -> Choice:
  match r:
    case None{}:
      Login{}
    case Some{s}:
      match s:
        case Soon{+a, +t}:
          limited.of(waits_for(now, cap, waits, t), a, t)

def choose.of(+now: Nat, +cap: Nat, waits: Nat, ms: List<&2, Mark>, f: Maybe<&2, Nat>) -> Choice:
  match f:
    case Some{a}:
      Use{a}
    case None{}:
      limited(now, cap, waits, soonest(ms))

def choose(x: In) -> Choice:
  match x:
    case In{+now, +cap, waits, +ms}:
      choose.of(now, cap, waits, ms, first(now, ms))
