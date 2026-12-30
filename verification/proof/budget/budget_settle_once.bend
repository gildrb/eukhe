import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ./base/settle.bend as BS

def Budget.budget_settle_once(id, act, again, a):
  BS.bs.inert(id, again, B.settle(id, act, a), BS.bs.settled(id, act, a))
