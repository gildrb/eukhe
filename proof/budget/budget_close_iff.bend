import Base
import ../../laws/budget.bend as Budget
import ./base/tree.bend as BT

def Budget.budget_close_iff(c, p):
  BT.bt.close_iff(c, p)
