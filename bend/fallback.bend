import Base

type Why is Data:
  Failed{n: Nat, retries: Nat}
  Login{}
  Quota{until: Nat}
  Unset{}

type Choice is Data:
  Keep{}
  Switch{m: Nat}
  Hold{until: Nat}
  End{k: Why}

type In is Data:
  In{k: Why, cands: List<&2, Nat>, defaults: List<&2, Nat>, tried: List<&2, Nat>}

def same(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n 0n:
      True{}
    case 0n 1n+q:
      False{}
    case 1n+p 0n:
      False{}
    case 1n+p 1n+q:
      same(p, q)

def tried_has(+m: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(same(m, x), tried_has(m, t))

def kept(k: Why) -> Bool:
  match k:
    case Failed{n, retries}:
      Nat.is_le(n, retries)
    case Login{}:
      False{}
    case Quota{until}:
      False{}
    case Unset{}:
      False{}

def none_left(k: Why) -> Choice:
  match k:
    case Failed{n, retries}:
      End{Failed{n, retries}}
    case Login{}:
      End{Login{}}
    case Quota{until}:
      Hold{until}
    case Unset{}:
      End{Unset{}}

def pick(+c: Nat, hit: Bool, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      rest
    case False{}:
      Some{c}

def first(cands: List<&2, Nat>, +tried: List<&2, Nat>) -> Maybe<&2, Nat>:
  match cands:
    case Nil{}:
      None{}
    case +c <> t:
      pick(c, tried_has(c, tried), first(t, tried))

def next.of(k: Why, m: Maybe<&2, Nat>) -> Choice:
  match m:
    case None{}:
      none_left(k)
    case Some{c}:
      Switch{c}

def next(cands: List<&2, Nat>, tried: List<&2, Nat>, k: Why) -> Choice:
  next.of(k, first(cands, tried))

def choose.if(k: Why, cands: List<&2, Nat>, tried: List<&2, Nat>, keep: Bool) -> Choice:
  match keep:
    case True{}:
      Keep{}
    case False{}:
      next(cands, tried, k)

def choose(x: In) -> Choice:
  match x:
    case In{+k, cands, defaults, tried}:
      choose.if(k, List.append(&2, Nat, cands, defaults), tried, kept(k))
