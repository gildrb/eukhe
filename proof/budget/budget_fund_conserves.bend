import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_fund_conserves(n, a, d):
  match n a:
    case B.Ask{x, m} B.Acct{f, s, l, o, hs, u}:
      (BS.bs.fund_net(x, f, s, l, o, hs, u, Nat.add(u, m), d), ({==}, ({==}, ({==}, {==}))))
