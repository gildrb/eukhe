import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/tree.bend as BT

def Budget.budget_carve_moves(ph, now, want, base, a, p, c, d, g):
  %g : BT.bt.Moves(now, want, base, a, d, _)
  BT.bt.moves(ph, now, want, base, a, d)
