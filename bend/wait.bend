import Base

type Sig is Data:
  Arrive{}
  Tick{}
  Cancel{}

type End is Data:
  Arrived{}
  Expired{}
  Cancelled{}

type W is Data:
  Open{left: Maybe<&2, Nat>}
  Over{}

def tick(left: Maybe<&2, Nat>) -> W:
  match left:
    case None{}:
      Open{None{}}
    case Some{m}:
      match m:
        case 0n:
          Over{}
        case 1n+q:
          Open{Some{q}}

def tick.out(left: Maybe<&2, Nat>) -> List<&2, End>:
  match left:
    case None{}:
      Nil{}
    case Some{m}:
      match m:
        case 0n:
          [Expired{}]
        case 1n+q:
          Nil{}

def next(w: W, s: Sig) -> W:
  match w:
    case Over{}:
      Over{}
    case Open{left}:
      match s:
        case Arrive{}:
          Over{}
        case Tick{}:
          tick(left)
        case Cancel{}:
          Over{}

def out(w: W, s: Sig) -> List<&2, End>:
  match w:
    case Over{}:
      Nil{}
    case Open{left}:
      match s:
        case Arrive{}:
          [Arrived{}]
        case Tick{}:
          tick.out(left)
        case Cancel{}:
          [Cancelled{}]

def go(xs: List<&2, Sig>, +w: W) -> List<&2, End>:
  match xs:
    case Nil{}:
      Nil{}
    case +s <> rest:
      List.append(&2, End, out(w, s), go(rest, next(w, s)))

def run(dl: Maybe<&2, Nat>, xs: List<&2, Sig>) -> List<&2, End>:
  match dl:
    case None{}:
      go(xs, Open{None{}})
    case Some{d}:
      match d:
        case 0n:
          [Expired{}]
        case 1n+m:
          go(xs, Open{Some{m}})

type Polled is Data:
  Polled{work: Bool, cancel: Bool, late: Bool}

def sig.when(b: Bool, x: Sig, rest: List<&2, Sig>) -> List<&2, Sig>:
  match b:
    case True{}:
      x <> rest
    case False{}:
      rest

def sigs(r: Polled) -> List<&2, Sig>:
  match r:
    case Polled{w, c, l}:
      sig.when(w, Arrive{}, sig.when(c, Cancel{}, sig.when(l, Tick{}, Nil{})))

def after(xs: List<&2, Sig>, w: W) -> W:
  match xs:
    case Nil{}:
      w
    case s <> rest:
      after(rest, next(w, s))

def start(dl: Maybe<&2, Nat>) -> W:
  match dl:
    case None{}:
      Open{None{}}
    case Some{d}:
      match d:
        case 0n:
          Over{}
        case 1n+m:
          Open{Some{m}}

def first(dl: Maybe<&2, Nat>) -> List<&2, End>:
  match dl:
    case None{}:
      Nil{}
    case Some{d}:
      match d:
        case 0n:
          [Expired{}]
        case 1n+m:
          Nil{}

def race(+w: W, r: Polled) -> W & List<&2, End>:
  +xs = sigs(r)
  (after(xs, w), go(xs, w))

def has_arrive(xs: List<&2, Sig>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Arrive{}:
          True{}
        case Tick{}:
          has_arrive(rest)
        case Cancel{}:
          has_arrive(rest)

def has_cancel(xs: List<&2, Sig>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Arrive{}:
          has_cancel(rest)
        case Tick{}:
          has_cancel(rest)
        case Cancel{}:
          True{}

def ticks(xs: List<&2, Sig>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Arrive{}:
          ticks(rest)
        case Tick{}:
          1n+ticks(rest)
        case Cancel{}:
          ticks(rest)

def reached(dl: Maybe<&2, Nat>, k: Nat) -> Bool:
  match dl:
    case None{}:
      False{}
    case Some{d}:
      Nat.is_le(d, k)

def stops(+dl: Maybe<&2, Nat>, +xs: List<&2, Sig>) -> Bool:
  Bool.or(has_cancel(xs), reached(dl, ticks(xs)))

def exits(+dl: Maybe<&2, Nat>, +xs: List<&2, Sig>) -> Bool:
  Bool.or(has_arrive(xs), stops(dl, xs))

def once(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n
