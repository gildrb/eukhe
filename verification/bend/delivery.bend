import Base

type Facts is Data:
  Facts{authorized: Bool, bound: Bool, settled: Bool, certified: Bool, current: Bool}

type Outcome is Data:
  Denied{unused: Bool}
  PermitSpent{}

def step(unused: Bool, facts: Facts) -> Outcome:
  match unused facts:
    case False{} _:
      Denied{False{}}
    case True{} Facts{True{}, True{}, True{}, True{}, True{}}:
      PermitSpent{}
    case True{} _:
      Denied{True{}}

def remaining(result: Outcome) -> Bool:
  match result:
    case Denied{unused}:
      unused
    case PermitSpent{}:
      False{}
