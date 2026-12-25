import Base
import ../../laws/budget.bend as Budget
import ../../spec/budget/ledger.bend as S
import ./base/tree.bend as BT

def Budget.budget_close_returns(c, p, p2, c2, d, g, clean):
  %g : BT.bt.Returns(p, S.free(c), S.spent(c), d, _)
  BT.bt.returns(c, p, d, clean)
