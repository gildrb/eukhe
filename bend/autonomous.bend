import Base
import ./verify.bend as V
import ./work_left.bend as Wl

type Answer is Data:
  Settled{}
  Broken{}

type Checks is Data:
  Unchecked{}
  Returned{}
  Ended{label: V.Label}

type Budget is Data:
  Working{}
  Short{}

type Facts is Data:
  Facts{on: Bool, answer: Answer, checks: Checks, budget: Budget, reading: Wl.Reading}

type Cause is Data:
  ByChecks{label: V.Label}
  ByBudget{}

type Step is Data:
  Off{}
  Hold{}
  Continue{}
  Stop{cause: Cause}
  Ask{}
  Finish{}

def go(s: Step, b: Budget) -> Step:
  match b:
    case Working{}:
      s
    case Short{}:
      Stop{ByBudget{}}

def passed(l: V.Label, r: Wl.Reading) -> Step:
  match r:
    case Wl.Unread{}:
      Ask{}
    case Wl.Finished{}:
      Stop{ByChecks{l}}
    case Wl.Left{}:
      Finish{}
    case Wl.Unjudged{}:
      Stop{ByChecks{l}}

def ended_working(l: V.Label, r: Wl.Reading) -> Step:
  match l:
    case V.Verified{}:
      passed(V.Verified{}, r)
    case V.Failed{}:
      Stop{ByChecks{V.Failed{}}}
    case V.Unverified{}:
      Stop{ByChecks{V.Unverified{}}}
    case V.Passed{}:
      passed(V.Passed{}, r)

def ended(l: V.Label, b: Budget, r: Wl.Reading) -> Step:
  match b:
    case Working{}:
      ended_working(l, r)
    case Short{}:
      Stop{ByChecks{l}}

def settled(c: Checks, b: Budget, r: Wl.Reading) -> Step:
  match c:
    case Unchecked{}:
      go(Continue{}, b)
    case Returned{}:
      go(Hold{}, b)
    case Ended{l}:
      ended(l, b, r)

def answered(a: Answer, c: Checks, b: Budget, r: Wl.Reading) -> Step:
  match a:
    case Settled{}:
      settled(c, b, r)
    case Broken{}:
      Off{}

def decide(f: Facts) -> Step:
  match f:
    case Facts{on, a, c, b, r}:
      match on:
        case True{}:
          answered(a, c, b, r)
        case False{}:
          Off{}
