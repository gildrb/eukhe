import Base
import ../../bend/budget.bend as B
import ../../bend/budget_share.bend as Bs
import ../../spec/budget/ledger.bend as S
import ../../laws/budget_share.bend as BudgetShare
import ./base/model.bend as BSM

def BudgetShare.budget_share_final_unshared(n, base, keep, want, less, free, now, until, some):
  BSM.bsm.ff(Bs.first(want <> less, n, B.Final{}, base, keep, free, now, until), Bs.last(want <> less, B.Final{}, base, keep, free, now, until), n, B.Final{}, base, keep, free, now, until, want <> less, BSM.bsm.first_ok(want <> less, n, B.Final{}, base, keep, free, now, until), {==}, some)
