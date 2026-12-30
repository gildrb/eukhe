import Base
import ../../bend/infer.bend as If
import ../../laws/infer_guard.bend as InferGuard
import ./base.bend as LAGuard

def InferGuard.infer_guard_periods(k, q, lo, hi):
  %Equal.sym(Nat, If.quarter(k), 1n+q, LAGuard.gb.quarter_at(1n+q, k, lo, hi)) : {If.periods.of(_) == 1n+q : Nat}
  {==}
