import Base
import ./budget.bend as B

def fits.of(l: Maybe<&2, B.Dim>) -> Bool:
  match l:
    case None{}:
      True{}
    case Some{d}:
      False{}

def fits(use: B.Use, base: B.Ask, keep: B.Ask, c: B.Ask, free: B.Amt, now: Nat, until: Nat) -> Bool:
  fits.of(B.lack(B.need(use, base, keep, c), free, now, until))

def agents(n: Nat) -> Nat:
  match n:
    case 0n:
      1n
    case 1n+p:
      1n+p

def amt.of(x: B.Ask) -> B.Amt:
  match x:
    case B.Ask{a, m}:
      a

def share.le(+k: Nat, x: B.Amt, r: B.Amt) -> Bool:
  match x r:
    case B.Amt{xc, xk, xn, xr} B.Amt{rc, rk, rn, rr}:
      Bool.and(Nat.is_le(xc, Nat.div(rc, k)), Nat.is_le(xk, Nat.div(rk, k)))

def share(n: Nat, use: B.Use, base: B.Ask, keep: B.Ask, c: B.Ask, free: B.Amt) -> Bool:
  share.le(agents(n), amt.of(c), B.sub4(free, amt.of(B.need(use, base, keep, B.Ask{B.zero(), 0n}))))

def within(n: Nat, use: B.Use, base: B.Ask, keep: B.Ask, c: B.Ask, free: B.Amt) -> Bool:
  match use:
    case B.Work{}:
      share(n, B.Work{}, base, keep, c, free)
    case B.Final{}:
      True{}
    case B.Side{}:
      share(n, B.Side{}, base, keep, c, free)

def ok(n: Nat, +use: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +free: B.Amt, now: Nat, until: Nat) -> Bool:
  Bool.and(fits(use, base, keep, c, free, now, until), within(n, use, base, keep, c, free))

def next(r: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match r:
    case None{}:
      None{}
    case Some{j}:
      Some{1n+j}

def first.or(b: Bool, r: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{0n}
    case False{}:
      next(r)

def first(xs: List<&2, B.Ask>, +n: Nat, +use: B.Use, +base: B.Ask, +keep: B.Ask, +free: B.Amt, +now: Nat, +until: Nat) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case Con{c, t}:
      first.or(ok(n, use, base, keep, c, free, now, until), first(t, n, use, base, keep, free, now, until))

def last.or(r: Maybe<&2, Nat>, b: Bool) -> Maybe<&2, Nat>:
  match r:
    case Some{j}:
      Some{1n+j}
    case None{}:
      match b:
        case True{}:
          Some{0n}
        case False{}:
          None{}

def last(xs: List<&2, B.Ask>, +use: B.Use, +base: B.Ask, +keep: B.Ask, +free: B.Amt, +now: Nat, +until: Nat) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case Con{c, t}:
      last.or(last(t, use, base, keep, free, now, until), fits(use, base, keep, c, free, now, until))

def start.pick(f: Maybe<&2, Nat>, l: Maybe<&2, Nat>) -> Nat:
  match f:
    case Some{j}:
      j
    case None{}:
      match l:
        case Some{j}:
          j
        case None{}:
          0n

def start(n: Nat, +use: B.Use, +base: B.Ask, +keep: B.Ask, +want: B.Ask, +less: List<&2, B.Ask>, +free: B.Amt, +now: Nat, +until: Nat) -> Nat:
  start.pick(first(want <> less, n, use, base, keep, free, now, until), last(want <> less, use, base, keep, free, now, until))
