import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_evidence_only_from_checks(s, e, h):
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      LALoopBounds.lb.unless(Bool.or(S.is_enter(e), S.is_judged(e)), LALoopBounds.lb.Kept(Lp.step(Lp.St{p, i, l, d, c, b, f, x}, e), x), h, LALoopBounds.lb.kept(e, p, i, l, d, c, b, f, x))
