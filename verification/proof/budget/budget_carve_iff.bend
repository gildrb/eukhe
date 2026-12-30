import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_carve_iff(ph, now, want, base, a):
  BT.bt.carve_iff(ph, now, want, base, a)
