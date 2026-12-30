import Base

type Facts is Data:
  Facts{busy: Bool, jobs: Nat, kernel_jobs: Nat, children: Nat, workflow_runs: Nat, wakes: Nat, unknown: Bool, limit_hit: Bool}

type Settle is Data:
  Finished{}
  Waiting{}
  GiveUp{}

def some(n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+p:
      True{}

def decide(pending: Bool, limit_hit: Bool) -> Settle:
  match pending:
    case False{}:
      Finished{}
    case True{}:
      match limit_hit:
        case True{}:
          GiveUp{}
        case False{}:
          Waiting{}

def settle(f: Facts) -> Settle:
  match f:
    case Facts{busy, jobs, kernel_jobs, children, workflow_runs, wakes, unknown, limit_hit}:
      decide(Bool.or(busy, Bool.or(some(jobs), Bool.or(some(kernel_jobs), Bool.or(some(children), Bool.or(some(workflow_runs), Bool.or(some(wakes), unknown)))))), limit_hit)
