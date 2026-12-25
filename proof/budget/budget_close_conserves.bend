import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_close_conserves(c, p, p2, c2, d, g, funded, ours):
  %g : BT.bt.Conserves(p, d, _)
  BT.bt.conserves(c, p, d, funded, ours)
