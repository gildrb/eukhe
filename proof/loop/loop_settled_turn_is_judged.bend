import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/judged.bend as LALoopJudged

def Loop.loop_settled_turn_is_judged(i, l, d, c, b, f, x, o, now, fu, hc):
  %LALoopJudged.lj.settled_own(i, l, d, c, b, f, x, o, False{}, now, fu) : {(S.act(_), S.phase(S.state(_))) == (Lp.Judge{i}, Lp.Judging{}) : Lp.Act & Lp.Phase}
  %hc : LALoopJudged.lj.If(_, {(S.act(Lp.settled.mine(False{}, o, i, l, d, c, b, f, x, now, fu)), S.phase(S.state(Lp.settled.mine(False{}, o, i, l, d, c, b, f, x, now, fu)))) == (Lp.Judge{i}, Lp.Judging{}) : Lp.Act & Lp.Phase})
  LALoopJudged.lj.settled_judged(c, o, i, l, d, b, f, x, now, fu)
