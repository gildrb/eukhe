import Base
import ./workflow.bend as W

def admit.fresh(hit: Maybe<&2, Nat>) -> W.Admit:
  match hit:
    case Some{i}:
      W.Reuse{i}
    case None{}:
      W.Spawn{}

def admit(prior: Maybe<&2, W.Sts>, k: Nat, rows: List<&2, W.Row>) -> W.Admit:
  match prior:
    case Some{s}:
      W.again(s)
    case None{}:
      admit.fresh(W.found(rows, k, 0n))

def concurrency.of(limits: W.Limits) -> Nat:
  match limits:
    case W.Limits{c, m}:
      c

def concurrency(c: Nat, cap: Nat) -> Nat:
  concurrency.of(W.effective(W.Limits{c, 0n}, cap))
