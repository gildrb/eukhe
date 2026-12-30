import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/judged.bend as LALoopJudged

def Loop.loop_confirmed_ends(i, l, d, c, b, f, x, ev, now, fu, h):
  %LALoopJudged.lj.judged_own(i, l, d, c, b, f, x, ev, False{}, now, fu) : {_ == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, c, b, f, Lp.Check{i, ev}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act}
  %h : LALoopJudged.lj.If(_, {Lp.judged.mine(False{}, i, l, d, c, b, f, x, ev, now, fu) == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, c, b, f, Lp.Check{i, ev}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act})
  LALoopJudged.lj.confirmed(c, ev, i, l, d, b, f, x, now, fu)
