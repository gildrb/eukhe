import Base

def one(xs: List<&2, Nat>, rest: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      0n <> rest
    case x <> t:
      {1n+x : Nat} <> one(t, rest)

def flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> t:
      one(xs, flat(t))

type St is Data:
  Start{}
  Mid{open: List<&2, Nat>, done: List<&2, List<&2, Nat>>}

def St.lists(st: St) -> List<&2, List<&2, Nat>>:
  match st:
    case Start{}:
      Nil{}
    case Mid{o, d}:
      o <> d

def step.item(n: Nat, st: St) -> Maybe<&2, St>:
  match n:
    case 0n:
      Some{Mid{Nil{}, St.lists(st)}}
    case 1n+x:
      match st:
        case Start{}:
          None{}
        case Mid{o, d}:
          Some{Mid{x <> o, d}}

def step(n: Nat, m: Maybe<&2, St>) -> Maybe<&2, St>:
  match m:
    case None{}:
      None{}
    case Some{st}:
      step.item(n, st)

def fold(ns: List<&2, Nat>) -> Maybe<&2, St>:
  match ns:
    case Nil{}:
      Some{Start{}}
    case n <> rest:
      step(n, fold(rest))

def unflat.fin(m: Maybe<&2, St>) -> Maybe<&2, List<&2, List<&2, Nat>>>:
  match m:
    case None{}:
      None{}
    case Some{st}:
      Some{St.lists(st)}

def unflat(ns: List<&2, Nat>) -> Maybe<&2, List<&2, List<&2, Nat>>>:
  unflat.fin(fold(ns))
