import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_carve_kept_short(now, want, base, a, d, g):
  BT.bt.kept_short(now, want, base, a, d, g)
