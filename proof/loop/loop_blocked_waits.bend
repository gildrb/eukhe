import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_blocked_waits(s, e, h):
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      LALoopBounds.lb.when(S.blocked(e), LALoopBounds.lb.Waits(Lp.step(Lp.St{p, i, l, d, c, b, f, x}, e), Lp.St{p, i, l, d, c, b, f, x}), h, LALoopBounds.lb.blocked(e, p, i, l, d, c, b, f, x))
