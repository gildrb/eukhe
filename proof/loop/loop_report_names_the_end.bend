import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_report_names_the_end(s, e, w, h):
  LALoopBounds.lb.tied_report(S.does(s, e), S.next(s, e), w, LALoopBounds.lb.tied(s, e), h)
