import Base
import ../../bend/budget.bend as B

def at(d: B.Dim, x: B.Amt) -> Nat:
  match d:
    case B.Cost{}:
      match x:
        case B.Amt{c, k, n, r}:
          c
    case B.Tok{}:
      match x:
        case B.Amt{c, k, n, r}:
          k
    case B.Time{}:
      0n
    case B.Calls{}:
      match x:
        case B.Amt{c, k, n, r}:
          n
    case B.Reqs{}:
      match x:
        case B.Amt{c, k, n, r}:
          r

def amt(x: B.Ask) -> B.Amt:
  match x:
    case B.Ask{a, m}:
      a

def ms(x: B.Ask) -> Nat:
  match x:
    case B.Ask{a, m}:
      m

def free(a: B.Acct) -> B.Amt:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      f

def spent(a: B.Acct) -> B.Amt:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      s

def lent(a: B.Acct) -> B.Amt:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      l

def over(a: B.Acct) -> B.Amt:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      o

def holds(a: B.Acct) -> List<&2, B.Hold>:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      h

def until(a: B.Acct) -> Nat:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      u

def held(+d: B.Dim, hs: List<&2, B.Hold>) -> Nat:
  match hs:
    case Nil{}:
      0n
    case Con{h, t}:
      match h:
        case B.Hold{i, x}:
          Nat.add(at(d, x), held(d, t))

def held_of.one(same: Bool, x: Nat, rest: Nat) -> Nat:
  match same:
    case True{}:
      Nat.add(x, rest)
    case False{}:
      rest

def held_of(+id: Nat, +d: B.Dim, hs: List<&2, B.Hold>) -> Nat:
  match hs:
    case Nil{}:
      0n
    case Con{h, t}:
      match h:
        case B.Hold{i, x}:
          held_of.one(Nat.is_eq(i, id), at(d, x), held_of(id, d, t))

def has(+id: Nat, hs: List<&2, B.Hold>) -> Bool:
  match hs:
    case Nil{}:
      False{}
    case Con{h, t}:
      match h:
        case B.Hold{i, x}:
          Bool.or(Nat.is_eq(i, id), has(id, t))

def net(+d: B.Dim, a: B.Acct) -> Nat:
  match a:
    case B.Acct{f, s, l, o, h, u}:
      Nat.add(at(d, f), Nat.add(held(d, h), Nat.add(at(d, s), at(d, l))))

def nothing() -> B.Ask:
  B.Ask{B.Amt{0n, 0n, 0n, 0n}, 0n}

def keep_of(u: B.Use, keep: B.Ask) -> B.Ask:
  match u:
    case B.Work{}:
      keep
    case B.Final{}:
      nothing()
    case B.Side{}:
      keep

def fits_in(u: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +f: B.Amt, +d: B.Dim) -> Bool:
  Nat.is_le(Nat.add(at(d, amt(c)), Nat.add(at(d, amt(base)), at(d, amt(keep_of(u, keep))))), at(d, f))

def on_time(u: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +now: Nat, +until: Nat) -> Bool:
  Nat.is_le(Nat.add(now, Nat.add(ms(c), Nat.add(ms(base), ms(keep_of(u, keep))))), until)

def fits(+u: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  Bool.and(fits_in(u, base, keep, c, f, B.Cost{}), Bool.and(fits_in(u, base, keep, c, f, B.Tok{}), Bool.and(on_time(u, base, keep, c, now, until), Bool.and(fits_in(u, base, keep, c, f, B.Calls{}), fits_in(u, base, keep, c, f, B.Reqs{})))))

def short_in(u: B.Use, +base: B.Ask, +keep: B.Ask, +c: B.Ask, +f: B.Amt, +now: Nat, +until: Nat, d: B.Dim) -> Bool:
  match d:
    case B.Time{}:
      Bool.not(on_time(u, base, keep, c, now, until))
    case B.Cost{}:
      Bool.not(fits_in(u, base, keep, c, f, B.Cost{}))
    case B.Tok{}:
      Bool.not(fits_in(u, base, keep, c, f, B.Tok{}))
    case B.Calls{}:
      Bool.not(fits_in(u, base, keep, c, f, B.Calls{}))
    case B.Reqs{}:
      Bool.not(fits_in(u, base, keep, c, f, B.Reqs{}))

def none_fit(+u: B.Use, +base: B.Ask, +keep: B.Ask, xs: List<&2, B.Ask>, +f: B.Amt, +now: Nat, +until: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, t}:
      Bool.and(Bool.not(fits(u, base, keep, x, f, now, until)), none_fit(u, base, keep, t, f, now, until))

def nth(i: Nat, xs: List<&2, B.Ask>) -> Maybe<&2, B.Ask>:
  match i:
    case 0n:
      match xs:
        case Nil{}:
          None{}
        case Con{x, t}:
          Some{x}
    case 1n+j:
      match xs:
        case Nil{}:
          None{}
        case Con{x, t}:
          nth(j, t)

def before(i: Nat, xs: List<&2, B.Ask>) -> List<&2, B.Ask>:
  match i:
    case 0n:
      Nil{}
    case 1n+j:
      match xs:
        case Nil{}:
          Nil{}
        case Con{x, t}:
          x <> before(j, t)

def last(xs: List<&2, B.Ask>, x: B.Ask) -> B.Ask:
  match xs:
    case Nil{}:
      x
    case Con{y, t}:
      last(t, y)

def le(+a: B.Ask, +b: B.Ask) -> Bool:
  Bool.and(Nat.is_le(at(B.Cost{}, amt(a)), at(B.Cost{}, amt(b))), Bool.and(Nat.is_le(at(B.Tok{}, amt(a)), at(B.Tok{}, amt(b))), Bool.and(Nat.is_le(at(B.Calls{}, amt(a)), at(B.Calls{}, amt(b))), Bool.and(Nat.is_le(at(B.Reqs{}, amt(a)), at(B.Reqs{}, amt(b))), Nat.is_le(ms(a), ms(b))))))

def plus(+a: B.Ask, +b: B.Ask) -> B.Ask:
  B.Ask{B.Amt{Nat.add(at(B.Cost{}, amt(a)), at(B.Cost{}, amt(b))), Nat.add(at(B.Tok{}, amt(a)), at(B.Tok{}, amt(b))), Nat.add(at(B.Calls{}, amt(a)), at(B.Calls{}, amt(b))), Nat.add(at(B.Reqs{}, amt(a)), at(B.Reqs{}, amt(b)))}, Nat.add(ms(a), ms(b))}

def allows(p: B.Phase, u: B.Use) -> Bool:
  match p u:
    case B.Working{} B.Work{}:
      True{}
    case B.Working{} B.Final{}:
      True{}
    case B.Working{} B.Side{}:
      True{}
    case B.WrapUp{} B.Work{}:
      False{}
    case B.WrapUp{} B.Final{}:
      True{}
    case B.WrapUp{} B.Side{}:
      True{}
    case B.Exhausted{} B.Work{}:
      False{}
    case B.Exhausted{} B.Final{}:
      False{}
    case B.Exhausted{} B.Side{}:
      False{}

def after(u: B.Use, p: B.Phase) -> B.Phase:
  match u:
    case B.Work{}:
      B.WrapUp{}
    case B.Final{}:
      B.Exhausted{}
    case B.Side{}:
      p

def working(p: B.Phase) -> Bool:
  match p:
    case B.Working{}:
      True{}
    case B.WrapUp{}:
      False{}
    case B.Exhausted{}:
      False{}

def granted(g: B.Grant) -> Bool:
  match g:
    case B.Granted{i, c, a, t}:
      True{}
    case B.Refused{w, p}:
      False{}

def carved(c: B.Carve) -> Bool:
  match c:
    case B.Carved{p, k}:
      True{}
    case B.Kept{w}:
      False{}

def closed(c: B.Close) -> Bool:
  match c:
    case B.Closed{p, k}:
      True{}
    case B.Busy{}:
      False{}

def short_to(g: B.Grant) -> Maybe<&2, B.Phase>:
  match g:
    case B.Granted{i, c, a, t}:
      None{}
    case B.Refused{w, p}:
      match w:
        case B.Short{d}:
          Some{p}
        case B.Held{}:
          None{}
        case B.Stopped{}:
          None{}

def kept_short(c: B.Carve) -> Bool:
  match c:
    case B.Carved{p, k}:
      False{}
    case B.Kept{w}:
      match w:
        case B.Short{d}:
          True{}
        case B.Held{}:
          False{}
        case B.Stopped{}:
          False{}

def no_holds(hs: List<&2, B.Hold>) -> Bool:
  match hs:
    case Nil{}:
      True{}
    case Con{h, t}:
      False{}

def none4(+a: B.Amt) -> Bool:
  Bool.and(Nat.is_eq(at(B.Cost{}, a), 0n), Bool.and(Nat.is_eq(at(B.Tok{}, a), 0n), Bool.and(Nat.is_eq(at(B.Calls{}, a), 0n), Nat.is_eq(at(B.Reqs{}, a), 0n))))

def idle(+c: B.Acct) -> Bool:
  Bool.and(no_holds(holds(c)), none4(lent(c)))

def empty() -> B.Acct:
  B.Acct{B.Amt{0n, 0n, 0n, 0n}, B.Amt{0n, 0n, 0n, 0n}, B.Amt{0n, 0n, 0n, 0n}, B.Amt{0n, 0n, 0n, 0n}, Nil{}, 0n}
