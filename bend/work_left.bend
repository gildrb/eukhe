import Base
import ./progress.bend as Pg

type Reading is Data:
  Unread{}
  Finished{}
  Left{}
  Unjudged{}

type Facts is Data:
  Facts{driven: Bool, queued: Bool, acted: Bool, funded: Bool, stall: Pg.Run, left: Nat, reading: Reading}

type Step is Data:
  Continue{left: Nat}
  Yield{}
  Ask{}

def by_reading(m: Nat, r: Reading) -> Step:
  match r:
    case Unread{}:
      Ask{}
    case Finished{}:
      Yield{}
    case Left{}:
      Continue{m}
    case Unjudged{}:
      Yield{}

def by_steps(n: Nat, r: Reading) -> Step:
  match n:
    case 0n:
      Yield{}
    case 1n+m:
      by_reading(m, r)

def decide.at(open: Bool, n: Nat, r: Reading) -> Step:
  match open:
    case True{}:
      by_steps(n, r)
    case False{}:
      Yield{}

def decide(f: Facts) -> Step:
  match f:
    case Facts{d, q, a, b, s, n, r}:
      decide.at(Bool.and(Bool.not(d), Bool.and(Bool.not(q), Bool.and(a, Bool.and(b, Bool.not(Pg.Run.stopped(s)))))), n, r)
