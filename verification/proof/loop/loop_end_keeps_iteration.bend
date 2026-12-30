import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_end_keeps_iteration(s, e, w, h):
  LALoopBounds.lb.ends_report(S.does(s, e), S.next(s, e), S.iter(s), w, LALoopBounds.lb.ends(s, e), h)
