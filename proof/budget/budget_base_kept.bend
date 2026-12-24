import Base
import ../../laws/budget.bend as Budget
import ../../bend/budget.bend as B
import ../../spec/budget/ledger.bend as S
import ./base/reserve.bend as BR

def Budget.budget_base_kept(use, p, id, now, base, keep, step, want, less, a, i, c, a2, lo, f, p2, id2, now2, k2, s2, g, within, ok, fresh, ontime):
  BR.br.base_kept(use, p, id, now, base, keep, step, want, less, a, i, c, a2, lo, f, p2, id2, now2, k2, s2, BR.br.res_is(use, p, id, now, base, keep, step, want, less, a, B.Granted{i, c, a2, lo}, g), within, ok, fresh, ontime)
