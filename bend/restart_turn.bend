import Base

def cap() -> Nat:
  3n

type Prior is Data:
  Clear{}
  Unsettled{}
  Ended{}

type Fact is Data:
  Reopened{made: Nat}
  GaveUp{prior: Prior}

type Next is Data:
  Continue{n: Nat}
  End{n: Nat}
  Relaunch{}
  Retire{}

def reopened(below: Bool, made: Nat) -> Next:
  match below:
    case True{}:
      Continue{1n+made}
    case False{}:
      End{made}

def gave_up(p: Prior) -> Next:
  match p:
    case Clear{}:
      Relaunch{}
    case Unsettled{}:
      Retire{}
    case Ended{}:
      Retire{}

def next(f: Fact) -> Next:
  match f:
    case Reopened{+made}:
      reopened(Nat.is_lt(made, cap()), made)
    case GaveUp{p}:
      gave_up(p)
