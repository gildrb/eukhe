import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/reserve.bend as BR

def Budget.budget_refuse_stopped(use, p, id, now, base, keep, step, want, less, a, no):
  BR.br.stopped(a, use, p, id, now, base, keep, step, want, less, no)
