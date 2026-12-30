import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_unfunded_never_starts(s, e, h):
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      LALoopBounds.lb.when(S.unfunded(e), LALoopBounds.lb.NoSub(Lp.step(Lp.St{p, i, l, d, c, b, f, x}, e)), h, LALoopBounds.lb.unfunded(e, p, i, l, d, c, b, f, x))
