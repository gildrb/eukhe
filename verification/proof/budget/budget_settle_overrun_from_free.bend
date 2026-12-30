import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_settle_overrun_from_free(id, act, a, d, open):
  match a:
    case B.Acct{f, s, l, o, hs, u}:
      BS.bs.from_free(id, act, f, s, l, o, hs, u, d, open)
