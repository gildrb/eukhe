import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_settle_within(id, act, a, d, open, within):
  match a:
    case B.Acct{f, s, l, o, hs, u}:
      BS.bs.within(id, act, f, s, l, o, hs, u, d, open, within)
