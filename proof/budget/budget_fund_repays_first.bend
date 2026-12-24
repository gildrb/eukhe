import Base
import ./base/amt.bend as BA
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_fund_repays_first(n, a, d):
  match n a:
    case B.Ask{+x, m} B.Acct{f, s, l, +o, hs, u}:
      (BA.ba.at_sub4(o, x, d), BS.bs.repays(x, f, o, d))
