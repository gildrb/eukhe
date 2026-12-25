import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_settle_conserves(id, act, a, d):
  match a:
    case B.Acct{f, s, l, o, hs, u}:
      BS.bs.conserve_if(B.held(id, hs), id, act, f, s, l, o, hs, u, d)
