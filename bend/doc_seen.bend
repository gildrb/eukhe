import Base

def cap() -> Nat:
  40n

def cols() -> Nat:
  512n

type Iv is Data:
  Iv{lo: Nat, hi: Nat}

def inside(+n: Nat, iv: Iv) -> Bool:
  match iv:
    case Iv{lo, hi}:
      Bool.and(Nat.is_le(lo, n), Nat.is_le(n, hi))

def mem.go(ivs: List<&2, Iv>, +n: Nat, hit: Bool) -> Bool:
  match ivs:
    case Nil{}:
      hit
    case iv <> rest:
      match hit:
        case True{}:
          True{}
        case False{}:
          mem.go(rest, n, inside(n, iv))

def mem(+n: Nat, ivs: List<&2, Iv>) -> Bool:
  mem.go(ivs, n, False{})

def points(xs: List<&2, Nat>) -> List<&2, Iv>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      Iv{x, x} <> points(rest)

type At is Data:
  At{line: Nat, width: Maybe<&2, Nat>}

def At.line(a: At) -> Nat:
  match a:
    case At{n, w}:
      n

def lines(ats: List<&2, At>) -> List<&2, Nat>:
  match ats:
    case Nil{}:
      Nil{}
    case a <> rest:
      At.line(a) <> lines(rest)

def unseen.put(+a: At, rest: List<&2, At>, seen: Bool) -> List<&2, At>:
  match seen:
    case True{}:
      rest
    case False{}:
      a <> rest

def unseen(+seen: List<&2, Iv>, ats: List<&2, At>) -> List<&2, At>:
  match ats:
    case Nil{}:
      Nil{}
    case +a <> rest:
      unseen.put(a, unseen(seen, rest), mem(At.line(a), seen))

def fits.w(w: Maybe<&2, Nat>) -> Bool:
  match w:
    case None{}:
      False{}
    case Some{x}:
      Nat.is_le(x, cols)

def fits(us: List<&2, At>) -> Bool:
  match us:
    case Nil{}:
      True{}
    case a <> rest:
      match a:
        case At{n, w}:
          Bool.and(fits.w(w), fits(rest))

def whole.go(few: Bool, us: List<&2, At>) -> Bool:
  match few:
    case True{}:
      fits(us)
    case False{}:
      False{}

type Show is Data:
  Show{line: Nat, cut: Maybe<&2, Nat>}

def shows.cut(whole: Bool) -> Maybe<&2, Nat>:
  match whole:
    case True{}:
      None{}
    case False{}:
      Some{cols}

def shows.put(+n: Nat, w: Maybe<&2, Nat>, rest: List<&2, Show>) -> List<&2, Show>:
  match w:
    case None{}:
      rest
    case Some{x}:
      Show{n, shows.cut(Nat.is_le(x, cols))} <> rest

def shows(us: List<&2, At>) -> List<&2, Show>:
  match us:
    case Nil{}:
      Nil{}
    case a <> rest:
      match a:
        case At{n, w}:
          shows.put(n, w, shows(rest))

type Check is Data:
  Check{unseen: List<&2, Nat>, shown: List<&2, Show>, whole: Bool}

def Check.unseen(c: Check) -> List<&2, Nat>:
  match c:
    case Check{u, s, w}:
      u

def Check.shown(c: Check) -> List<&2, Show>:
  match c:
    case Check{u, s, w}:
      s

def Check.whole(c: Check) -> Bool:
  match c:
    case Check{u, s, w}:
      w

def check.go(+u: List<&2, At>) -> Check:
  Check{lines(u), shows(List.take(&2, At, u, cap)), whole.go(Nat.is_le(List.length(&2, At, u), cap), u)}

def check(+seen: List<&2, Iv>, ats: List<&2, At>) -> Check:
  check.go(unseen(seen, ats))

type Step is Data:
  Step{applied: Bool, seen: List<&2, Iv>}

def Step.applied(s: Step) -> Bool:
  match s:
    case Step{a, seen}:
      a

def Step.seen(s: Step) -> List<&2, Iv>:
  match s:
    case Step{a, seen}:
      seen

def reveal(u: List<&2, Nat>, seen: List<&2, Iv>, whole: Bool) -> List<&2, Iv>:
  match whole:
    case True{}:
      List.append(&2, Iv, points(u), seen)
    case False{}:
      seen

def edit.fin(seen: List<&2, Iv>, u: List<&2, Nat>, whole: Bool) -> Step:
  match u:
    case Nil{}:
      Step{True{}, seen}
    case +x <> +rest:
      Step{False{}, reveal(x <> rest, seen, whole)}

def edit.go(seen: List<&2, Iv>, c: Check) -> Step:
  match c:
    case Check{u, s, w}:
      edit.fin(seen, u, w)

def edit(+seen: List<&2, Iv>, ats: List<&2, At>) -> Step:
  edit.go(seen, check(seen, ats))

type Rec is Data:
  Rec{tag: Nat, runs: List<&2, Iv>}

def Rec.tag(r: Rec) -> Nat:
  match r:
    case Rec{t, s}:
      t

def Rec.runs(r: Rec) -> List<&2, Iv>:
  match r:
    case Rec{t, s}:
      s

def reload.put(+r: Rec, rest: List<&2, Rec>, keep: Bool) -> List<&2, Rec>:
  match keep:
    case True{}:
      r <> rest
    case False{}:
      rest

def reload(+live: Nat, log: List<&2, Rec>) -> List<&2, Rec>:
  match log:
    case Nil{}:
      Nil{}
    case +r <> rest:
      reload.put(r, reload(live, rest), Nat.is_eq(Rec.tag(r), live))

def restored(rs: List<&2, Rec>) -> List<&2, Iv>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      List.append(&2, Iv, Rec.runs(r), restored(rest))
