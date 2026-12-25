import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/reserve.bend as BR

def Budget.budget_fund_resumes(id, now, base, keep, step, c, a, fresh):
  BR.br.resumes(c, base, keep, step, a, id, now, fresh)
