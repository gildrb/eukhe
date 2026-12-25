import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_enter_starts_fresh(s, lim, c, t, now, off):
  match s:
    case Lp.St{p, i, l, d, c0, b, f, x}:
      LALoopBounds.lb.enter_fresh(p, i, l, d, c0, b, f, x, lim, c, t, now, off)
