import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_restart_rejudges(s, e, k, h):
  LALoopBounds.lb.tied_judge(S.does(s, e), S.next(s, e), k, LALoopBounds.lb.tied(s, e), h)
