import Base
import ./infer.bend as If

type St is Data:
  St{k: Nat, seen: List<&2, Nat>, n: Nat}

type Next is Data:
  Goes{st: St}
  Cuts{at: Nat, period: Nat}

def start(k: Nat) -> St:
  St{k, Nil{}, 0n}

def shortest.pick(m: Maybe<&2, Nat>, hit: Bool, q: Nat) -> Maybe<&2, Nat>:
  match m:
    case Some{p}:
      Some{p}
    case None{}:
      match hit:
        case True{}:
          Some{1n+q}
        case False{}:
          None{}

def shortest.go(+s: List<&2, Nat>, +k: Nat, n: Nat) -> Maybe<&2, Nat>:
  match n:
    case 0n:
      None{}
    case 1n++q:
      shortest.pick(shortest.go(s, k, q), Nat.is_le(Nat.sub(k, 1n+q), If.cycle(s, q)), q)

def covers(k: Nat, s: List<&2, Nat>) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+j:
      match s:
        case Nil{}:
          False{}
        case x <> rest:
          covers(j, rest)

def shortest.of(full: Bool, +s: List<&2, Nat>, +k: Nat) -> Maybe<&2, Nat>:
  match full:
    case True{}:
      shortest.go(s, k, If.periods(k))
    case False{}:
      None{}

def shortest(+s: List<&2, Nat>, +k: Nat) -> Maybe<&2, Nat>:
  shortest.of(covers(k, s), s, k)

def feed.of(m: Maybe<&2, Nat>, k: Nat, s: List<&2, Nat>, n: Nat) -> Next:
  match m:
    case None{}:
      Goes{St{k, s, 1n+n}}
    case Some{p}:
      Cuts{1n+n, p}

def feed(st: St, x: Nat) -> Next:
  match st:
    case St{+k, seen, n}:
      +s = {x <> seen : List<&2, Nat>}
      feed.of(shortest(s, k), k, s, n)
