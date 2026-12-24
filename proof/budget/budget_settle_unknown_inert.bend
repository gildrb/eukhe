import Base
import ../../laws/budget.bend as Budget
import ./base/settle.bend as BS

def Budget.budget_settle_unknown_inert(id, act, a, miss):
  BS.bs.inert(id, act, a, miss)
