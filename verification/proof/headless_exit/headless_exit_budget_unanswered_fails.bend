import Base
import ../../bend/headless_exit.bend as Hx
import ../../laws/headless_exit.bend as HeadlessExit
import ./base.bend as LAHeadlessExit

def hxu.deadline(cf: Bool, -r: Hx.Run, -p: Hx.Primary, -c: Bool) -> {HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, Hx.BudgetDeadline{}, r, p, c, False{}})) == 1n : Nat}:
  match cf:
    case True{}:
      {==}
    case False{}:
      {==}

def HeadlessExit.headless_exit_budget_unanswered_fails(cf, w, r, p, c):
  %Equal.sym(Nat, HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, Hx.BudgetDeadline{}, r, p, c, False{}})), 1n, hxu.deadline(cf, r, p, c)) : {[_, HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.BudgetRefused{}}, p, c, False{}})), HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PBudgetRefused{}, c, False{}}))] == [1n, 1n, 1n] : List<&2, Nat>}
  %Equal.sym(Nat, HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, w, Hx.Unanswered{Hx.BudgetRefused{}}, p, c, False{}})), 1n, LAHeadlessExit.hx.facts_fail(cf, w, Hx.Unanswered{Hx.BudgetRefused{}}, p, c, False{}, {==})) : {[1n, _, HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PBudgetRefused{}, c, False{}}))] == [1n, 1n, 1n] : List<&2, Nat>}
  %Equal.sym(Nat, HeadlessExit.code_of(Hx.decide(Hx.Facts{cf, w, r, Hx.PBudgetRefused{}, c, False{}})), 1n, LAHeadlessExit.hx.facts_fail(cf, w, r, Hx.PBudgetRefused{}, c, False{}, LAHeadlessExit.hx.run_fails(r, Hx.PBudgetRefused{}, c, False{}, {==}))) : {[1n, 1n, _] == [1n, 1n, 1n] : List<&2, Nat>}
  {==}
