import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/reserve.bend as BR

def Budget.budget_refuse_held(use, p, id, now, base, keep, step, want, less, a, ok, dup):
  BR.br.dup(a, use, p, id, now, base, keep, step, want, less, ok, dup)
