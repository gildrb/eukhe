import Base
import ../base/logic/logic.bend as Logic
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_failed_turn_counts(i, l, d, c, b, f, x, now, fu, hc):
  match c:
    case Lp.NoCond{}:
      Logic.absurd({(S.does(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}), S.fails(S.next(Lp.St{Lp.Turn{}, i, l, d, Lp.NoCond{}, b, f, x}, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}))) == (Lp.Judge{i}, 1n+f) : Lp.Act & Nat}, hc)
    case Lp.Until{cmd}:
      %LALoopBounds.lb.turn_mine(i, l, d, Lp.Until{cmd}, b, f, x, Lp.Errored{}, False{}, now, fu) : {(S.act(_), S.fails(S.state(_))) == (Lp.Judge{i}, 1n+f) : Lp.Act & Nat}
      {==}
    case Lp.While{cmd}:
      %LALoopBounds.lb.turn_mine(i, l, d, Lp.While{cmd}, b, f, x, Lp.Errored{}, False{}, now, fu) : {(S.act(_), S.fails(S.state(_))) == (Lp.Judge{i}, 1n+f) : Lp.Act & Nat}
      {==}
    case Lp.Stated{u, t}:
      %LALoopBounds.lb.turn_mine(i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Errored{}, False{}, now, fu) : {(S.act(_), S.fails(S.state(_))) == (Lp.Judge{i}, 1n+f) : Lp.Act & Nat}
      {==}
