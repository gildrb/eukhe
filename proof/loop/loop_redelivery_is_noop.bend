import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_redelivery_is_noop(s, e, h):
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      LALoopBounds.lb.when(S.once(e), LALoopBounds.lb.Noop(Lp.step(Lp.St{p, i, l, d, c, b, f, x}, e), e), h, LALoopBounds.lb.noop(e, p, i, l, d, c, b, f, x))
