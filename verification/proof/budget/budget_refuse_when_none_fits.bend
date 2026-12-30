import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/reserve.bend as BR

def Budget.budget_refuse_when_none_fits(use, p, id, now, base, keep, step, want, less, a, ok, fresh, none):
  BR.br.none_short(a, use, p, id, now, base, keep, step, want, less, ok, fresh, none)
