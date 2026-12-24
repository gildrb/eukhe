import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_carve_kept_why(now, want, base, a):
  ({==}, ({==}, BT.bt.kept_why(now, want, base, a)))
