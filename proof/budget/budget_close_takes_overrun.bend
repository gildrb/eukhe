import Base
import ../../laws/budget.bend as Budget
import ../../spec/budget/ledger.bend as S
import ./base/tree.bend as BT

def Budget.budget_close_takes_overrun(c, p, p2, c2, d, g):
  %g : BT.bt.Takes(p, S.free(c), S.spent(c), S.over(c), d, _)
  BT.bt.takes(c, p, d)
