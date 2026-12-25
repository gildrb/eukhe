import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_unfunded_stops(i, l, d, c, b, f, x, ev, now, hg, hf):
  +j = i
  (%LALoopBounds.lb.go_fresh(c, ev, j, f, l, d, b, x, now, False{}, hg, hf) : {(S.act(_), S.phase(S.state(_))) == (Lp.Report{Lp.OutOfBudget{}}, Lp.Ended{Lp.OutOfBudget{}}) : Lp.Act & Lp.Phase}; {==},
   %LALoopBounds.lb.ran(j, l, d, b, f, x, now, False{}) : {(S.act(_), S.phase(S.state(_))) == (Lp.Report{Lp.OutOfBudget{}}, Lp.Ended{Lp.OutOfBudget{}}) : Lp.Act & Lp.Phase}; {==})
