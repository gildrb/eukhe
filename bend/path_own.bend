import Base
import ./tools.bend as Tl
import ./path_policy.bend as Pp

type Rule is Data:
  Tree{p: List<&2, Nat>}
  Dir{p: List<&2, Nat>}

type Wc is Data:
  Judged{c: Pp.Cls}
  Own{i: Nat}

def names(r: Rule, +at: List<&2, Nat>) -> Bool:
  match r:
    case Tree{p}:
      Pp.under(p, at)
    case Dir{+p}:
      Bool.or(Tl.ids.eq(at, p), Pp.parent_is(at, p))

def first.pick(hit: Bool, i: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      Some{i}
    case False{}:
      rest

def first(rs: List<&2, Rule>, +at: List<&2, Nat>, +i: Nat) -> Maybe<&2, Nat>:
  match rs:
    case Nil{}:
      None{}
    case r <> rest:
      first.pick(names(r, at), i, first(rest, at, 1n+i))

def of(m: Maybe<&2, Nat>, c: Pp.Cls) -> Wc:
  match m:
    case None{}:
      Judged{c}
    case Some{i}:
      Own{i}

def class(rs: List<&2, Rule>, +at: List<&2, Nat>, c: Pp.Cls, w: Bool) -> Wc:
  match w:
    case True{}:
      of(first(rs, at, 0n), c)
    case False{}:
      Judged{c}
