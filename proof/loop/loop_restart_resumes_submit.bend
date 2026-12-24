import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_restart_resumes_submit(s, e, k, t, h):
  LALoopBounds.lb.tied_submit(S.does(s, e), S.next(s, e), k, t, LALoopBounds.lb.tied(s, e), h)
