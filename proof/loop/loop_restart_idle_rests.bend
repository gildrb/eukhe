import Base
import ../base/logic/logic.bend as Logic
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds

def Loop.loop_restart_idle_rests(s, h):
  match s:
    case Lp.St{p, i, l, d, c, b, f, x}:
      match p:
        case Lp.Off{}:
          {==}
        case Lp.Armed{}:
          {==}
        case Lp.Turn{}:
          Logic.absurd_true({S.does(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Restart{}) == Lp.Rest{} : Lp.Act}, h)
        case Lp.Judging{}:
          Logic.absurd_true({S.does(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Restart{}) == Lp.Rest{} : Lp.Act}, h)
        case Lp.Paused{}:
          {==}
        case Lp.Ended{w}:
          {==}
