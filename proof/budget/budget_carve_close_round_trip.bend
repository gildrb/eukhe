import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_carve_close_round_trip(ph, now, want, base, a, p, c, g):
  %g : BT.bt.Round(a, _)
  BT.bt.round(ph, now, want, base, a)
