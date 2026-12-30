import Base

def tick.put(at: Bool, r: Nat) -> Nat:
  match at:
    case True{}:
      0n
    case False{}:
      1n+r

def tick(+h: Nat, +r: Nat) -> Nat:
  tick.put(Nat.is_eq(1n+r, h), r)

def since(c: Nat, +h: Nat, r: Nat) -> Nat:
  match c:
    case 0n:
      r
    case 1n+p:
      since(p, h, tick(h, r))

def age(+h: Nat, c: Nat, d: Nat) -> Nat:
  Nat.add(since(c, h, 0n), d)

def fresh(m: Nat, a: Nat) -> Bool:
  Nat.is_le(a, m)

type Busy is Data:
  NoBusy{}
  Unread{}
  Stamp{at: Nat}

type Facts is Data:
  Facts{failed: Bool, archived: Bool, lease: Maybe<&2, Nat>, busy: Busy, now: Nat, max: Nat, skew: Nat}

type Veto is Data:
  Revive{}
  GaveUp{}
  Archived{}
  Leased{pid: Nat}
  NoEvidence{}
  Stale{}

def fresh_at(+at: Nat, +now: Nat, m: Nat, skew: Nat) -> Bool:
  Bool.and(Nat.is_le(at, Nat.add(now, skew)), fresh(m, Nat.sub(now, at)))

def veto.fresh(ok: Bool) -> Veto:
  match ok:
    case True{}:
      Revive{}
    case False{}:
      Stale{}

def veto.busy(b: Busy, now: Nat, m: Nat, skew: Nat) -> Veto:
  match b:
    case NoBusy{}:
      NoEvidence{}
    case Unread{}:
      Stale{}
    case Stamp{at}:
      veto.fresh(fresh_at(at, now, m, skew))

def veto.lease(l: Maybe<&2, Nat>, b: Busy, now: Nat, m: Nat, skew: Nat) -> Veto:
  match l:
    case Some{pid}:
      Leased{pid}
    case None{}:
      veto.busy(b, now, m, skew)

def veto.archived(a: Bool, l: Maybe<&2, Nat>, b: Busy, now: Nat, m: Nat, skew: Nat) -> Veto:
  match a:
    case True{}:
      Archived{}
    case False{}:
      veto.lease(l, b, now, m, skew)

def veto(f: Facts) -> Veto:
  match f:
    case Facts{failed, a, l, b, now, m, skew}:
      match failed:
        case True{}:
          GaveUp{}
        case False{}:
          veto.archived(a, l, b, now, m, skew)
