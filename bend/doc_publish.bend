import Base

type Seen is Data:
  Same{}
  Gone{}
  Moved{}

type Step is Data:
  Place{}
  Rebase{}
  Refuse{}

def bound() -> Nat:
  3n

def step.moved(lt: Bool) -> Step:
  match lt:
    case True{}:
      Rebase{}
    case False{}:
      Refuse{}

def step(n: Nat, s: Seen) -> Step:
  match s:
    case Same{}:
      Place{}
    case Gone{}:
      Refuse{}
    case Moved{}:
      step.moved(Nat.is_lt(n, bound()))
